"""Run on an Apple Silicon desktop against a desktop-test bundle."""
from contextlib import contextmanager
import ctypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
from queue import Queue
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit

DESKTOP = Path(__file__).resolve().parents[1]
APP = DESKTOP / "src-tauri/target/debug/bundle/macos/AI4ld.app"
EXE = APP / "Contents/MacOS/ai4ld-desktop"
MODE = os.environ.get("AI4LD_REVIEW_MODE")
if not __debug__:
    raise SystemExit("Desktop samples require Python assertions")
if MODE not in ("background", "foreground") or not os.environ.get("AI4LD_REVIEW_CALLER"):
    raise SystemExit("Use scripts/review-desktop to run a desktop sample")
BACKGROUND = MODE == "background"
CALLER = Path(os.environ["AI4LD_REVIEW_CALLER"])
EVIDENCE = Path(os.environ["AI4LD_REVIEW_EVIDENCE"])
TEMP_ROOT = Path(os.environ["AI4LD_REVIEW_TMP"])
LAUNCH = [EXE, "--background"] if BACKGROUND else [EXE]
SANDBOX = ctypes.CDLL("/usr/lib/libsandbox.dylib").sandbox_check


def access_cli(home, env, *, trace=False):
    command = [DESKTOP.parent / "target/debug/ai4ld", "access"]

    def access(*args, failure=None):
        result = subprocess.run([*command, *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=15)
        diagnostics = [json.loads(line) for line in result.stderr.splitlines()]
        if trace:
            print(args[0], result.stdout.strip(), diagnostics)
        if failure is not None:
            assert result.returncode == 1 and not result.stdout, result.stderr
            if not trace:
                assert len(diagnostics) == 1, diagnostics
            assert diagnostics[-1]["code"] == failure, diagnostics
            return diagnostics[-1]
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    return command, access


def check_native_headers(kind, headers):
    # Only the browser identification fields on synthetic loopback requests.
    import re
    agent = headers.get("User-Agent", "")
    brands = headers.get("Sec-CH-UA")
    platform = headers.get("Sec-CH-UA-Platform")
    print("native", kind, agent, brands, platform)
    version = re.search(r"Chrome/(\d+)\.", agent)
    assert version and "Macintosh" in agent and "Electron" not in agent
    if kind != "GET":
        assert brands and platform
    if brands is not None:
        assert f'"Chromium";v="{version.group(1)}"' in brands
    if platform is not None:
        assert platform == '"macOS"'


def wait_for(condition):
    for _ in range(150):
        if condition():
            return
        time.sleep(0.05)
    raise AssertionError(condition)


# A task page can finish loading behind the settings panel while its
# native view is only one pixel high. Wait for the real CEF click point.
def paint_signal(button=False):
    if not button:
        return b"""<script>addEventListener('pageshow', () =>
          requestAnimationFrame(() => requestAnimationFrame(() => {
            if (document.body) fetch('/painted'+location.pathname)
          })))</script>"""
    return b"""<script>addEventListener('pageshow', () => {
      let ready = false;
      function check() {
        const hit = document.elementFromPoint(60,50);
        const clickable = document.visibilityState === 'visible' &&
          hit?.matches('button:enabled') &&
          hit.checkVisibility({opacityProperty:true,visibilityProperty:true});
        if (clickable && ready) {
          fetch('/painted'+location.pathname);
          return;
        }
        ready = clickable;
        requestAnimationFrame(check);
      }
      requestAnimationFrame(check);
    })</script>"""


def wait_for_button(ui, server, page, path):
    try:
        wait_for(lambda: "/painted" + path in server.paths)
    except AssertionError:
        state = ui.view()
        ui.step(f"height {page}")
        print("button not ready", path, "selected", state.get("selected"),
              "available", state["available"], "settings open", bool(state["access"]),
              "document requests", server.paths.count(path))
        raise


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        path = urlsplit(self.path).path
        cookie = self.headers.get("Cookie")
        self.server.paths.append(path)
        if path == "/delayed.js":
            self.server.pending.set()
            if self.server.release.wait(10):
                self.send_response(200)
                self.send_header("Content-Type", "text/javascript")
                self.end_headers()
                self.wfile.write(b"fetch('/loaded')")
            return
        if path == "/redirect":
            self.server.loading.set()
            assert self.server.release.wait(10)
            self.send_response(302)
            self.send_header("Location", "/study")
            self.end_headers()
            return
        if path == "/paper":
            self.server.cookies.append(cookie)
        if path == "/study":
            self.server.study_cookies.append(cookie)
        if path.startswith("/storage/"):
            self.server.storage.put(self.path)
        if path == "/asset":
            self.send_response(200)
            self.send_header("Cache-Control", "public, max-age=3600")
            self.send_header("Content-Length", "6")
            self.end_headers()
            self.wfile.write(b"shared")
            return
        if path.startswith("/check/"):
            self.server.reports.put(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        if path == "/paper":
            self.send_header("Set-Cookie", "paper=retained; Max-Age=3600; Path=/")
            self.send_header("Set-Cookie", "session=short; Path=/")
            self.send_header("Set-Cookie", "trial=active; Max-Age=3600; Path=/")
        if path == "/study":
            self.send_header("Set-Cookie", "trial=expired; Max-Age=0; Path=/")
        self.end_headers()
        if path in {"/paper", "/frame"}:
            self.wfile.write(SAMPLE.encode())
        elif path == "/inline":
            self.wfile.write(b"""<title>Index</title><button style="width:200px;height:100px"
                onclick="history.pushState(null, '', '#abstract')">Read abstract</button>""")
            self.wfile.write(paint_signal(button=True))
        elif path == "/details":
            self.wfile.write(b"<title>Methods</title><h1>Materials and methods</h1>")
        elif path == "/study":
            self.wfile.write(STUDY.encode())
            self.wfile.write(paint_signal())


STORAGE = """
const prior = localStorage.paper;
const tab = sessionStorage.paper;
localStorage.paper = sessionStorage.paper = "seen";
fetch("/asset").then(r => r.text()).then(body =>
  fetch("/storage" + location.pathname + "/" + prior + "/" + tab + "/" + body));
"""

STUDY = """<!doctype html><title>Coastal ecology</title>
<style>body{margin:8% 10%;font:18px system-ui;color:#173637}
h1{font:600 42px/1.2 Georgia}p{color:#287066}</style>
<body><p>Coastal ecology　 /　 2026</p><h1>Tidal cycles and coastal ecology</h1><hr>
<p>Field observations</p>Intertidal communities in sheltered bays
<script>""" + STORAGE + "</script>"

SAMPLE = """<!doctype html><meta charset="utf-8"><title>Open Research</title>
<style>body{margin:8% 10%;font:18px system-ui;color:#173637}
h1{font:600 42px/1.2 Georgia}iframe{border:0;width:100%}p{color:#287066}</style>
<body><script>
const role = top === self ? "paper" : "frame";
if (role === "paper") {
  """ + STORAGE + """
  document.body.insertAdjacentHTML("beforeend",
    '<p>Open Research　 /　 2026</p><h1>Light and the changing seasons</h1><hr><iframe src="/frame"></iframe>');
} else {
  window.open("/unmanaged", "_blank");
  document.body.insertAdjacentHTML("beforeend","<p>Supplementary material</p>Observations from the northern hemisphere");
}
const bridge = !!(window.__TAURI_INTERNALS__ || window.__TAURI__);
window.ipc?.postMessage("isolation fixture");
requestAnimationFrame(() => requestAnimationFrame(() =>
  fetch("/check/" + role + "?bridge=" + bridge)));
if (role === "paper") {
  const delayed = document.createElement("script");
  delayed.src = "/delayed.js";
  document.body.append(delayed);
}
</script>"""


def helpers(pid):
    rows = subprocess.check_output(["ps", "-ax", "-o", "pid=,ppid=,command="], text=True)
    renderers = 0
    pids = []
    for line in rows.splitlines():
        parts = line.strip().split(maxsplit=2)
        if len(parts) != 3 or int(parts[1]) != pid:
            continue
        child, args = int(parts[0]), parts[2]
        assert "--no-sandbox" not in args and SANDBOX(child, None, 0) == 1
        role = next(x for x in args.split() if x.startswith("--type="))
        print(child, role, "sandboxed")
        renderers += role == "--type=renderer"
        pids.append(child)
    assert renderers >= 2
    return pids


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def probe(name):
    path = TEMP_ROOT / name
    if not path.exists():
        subprocess.run(["swiftc", DESKTOP / f"tests/{name}.swift", "-o", path], check=True)
    return path


def window_id(pid, *, diagnose=False):
    args = [probe("window"), str(pid)]
    if diagnose:
        args.append("--diagnose")
    window = subprocess.check_output(args, text=True).strip()
    if window == "hidden":
        return None
    if not window.isdecimal() or int(window) <= 0:
        raise ValueError(f"invalid window id for PID {pid}: {window!r}")
    return window


def capture(pid, name):
    assert not BACKGROUND
    window = window_id(pid)
    assert window, (pid, name)
    path = EVIDENCE / f"{name}.png"
    print("capture", name, "pid", pid, "window", window)
    subprocess.run(["screencapture", "-x", "-o", "-t", "png", "-l", window, path], check=True)
    with path.open("rb") as stream:
        assert stream.read(8) == b"\x89PNG\r\n\x1a\n", path


class Desktop:
    def __init__(self, app):
        self.app = app
        self.events = Queue()
        self.views = Queue()
        self.reader = threading.Thread(target=self.receive, daemon=True)
        self.reader.start()
        assert {self.event(15), self.event(15)} == {"ui loaded", "context initialized"}
        if BACKGROUND:
            assert window_id(app.pid) is None

    def receive(self):
        for line in self.app.stdout:
            if line.startswith("view "):
                self.views.put(json.loads(line[5:]))
            else:
                print(line.strip())
                self.events.put(line.strip())

    def event(self, timeout=10):
        return self.events.get(timeout=timeout)

    def remaining_events(self):
        self.reader.join(timeout=5)
        assert not self.reader.is_alive()
        return [self.event() for _ in range(self.events.qsize())]

    def step(self, name):
        if name == "exit" and BACKGROUND:
            visible = window_id(self.app.pid, diagnose=True)
            if visible is not None:
                raise AssertionError(f"background host visible before exit: pid={self.app.pid} window={visible}")
        print(name, file=self.app.stdin, flush=True)

    def view(self):
        self.step("view")
        return self.views.get(timeout=5)

    def confirm_preparations(self, items):
        # A queued entry can acquire a task or reach the capacity limit
        # between preview and confirmation. Recheck each changed preview.
        summary = f"{len(items)} 项服务准备"
        wait_for(lambda: summary in self.view()["prompt"])
        preview = self.view()["prompt"]
        while True:
            assert summary in preview and all(item["latest"]["id"][:8] in preview for item in items), preview
            self.step("confirm")
            wait_for(lambda: self.view()["prompt"] != preview)
            preview = self.view()["prompt"]
            if "等待浏览器" in preview:
                return
            assert "占用已变化" in preview, preview
            print("updated preview", preview)

    def screenshot(self, name):
        print("view", name, json.dumps(self.view(), ensure_ascii=False))
        capture(self.app.pid, name)


@contextmanager
def desktop(home, env):
    with subprocess.Popen(LAUNCH, cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as app:
        print("host", app.pid)
        try:
            yield Desktop(app)
        finally:
            if app.poll() is None:
                app.kill()


def visit(home, server, restart):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    with subprocess.Popen([EXE], env=env, cwd=home, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as app:
        print("host", app.pid)

        def opened(event):
            prefix = "isolated contexts "
            assert event.startswith(prefix), event
            return int(event[len(prefix):])

        def check_view(path, title, tabs, **expected):
            expected.update(address=env["AI4LD_TEST_URL"].replace("/paper", path) if path else "",
                            selected=title, tabs=tabs)
            until = time.monotonic() + 4
            while True:
                view = ui.view()
                if all(view.get(k) == v for k, v in expected.items()):
                    return
                assert time.monotonic() < until, (view, expected)
                time.sleep(0.1)

        try:
            ui = Desktop(app)
            step = ui.step
            check_view("", None, [], back=False, forward=False, reload=False)
            assert server.paths.count("/paper") == int(restart)
            step("open")
            assert {server.reports.get(timeout=10) for _ in range(2)} == {
                "/check/paper?bridge=false", "/check/frame?bridge=false"
            }
            prior = "seen" if restart else "undefined"
            assert server.storage.get(timeout=5) == f"/storage/paper/{prior}/undefined/shared"
            observed = helpers(app.pid)
            assert server.cookies[-1] == ("paper=retained" if restart else None)
            check_view("/paper", "Open Research", ["Open Research"])
            ui.screenshot("reopened" if restart else "page")
            initial = {ui.event(3) for _ in range(3)}
            assert {"discarded main", "discarded frame"} <= initial
            first = opened((initial - {"discarded main", "discarded frame"}).pop())
            if restart:
                step("fail")
                wait_for(lambda: "ERR_UNSAFE_PORT" in ui.view()["reason"])
                ui.screenshot("failure")
                step("exit_on_failure")
            else:
                step("new")
                second = opened(ui.event(3))
                assert first != second
                check_view("", "新标签页", ["Open Research", "新标签页"], reload=False)
                step("redirect")
                assert server.loading.wait(5) and server.pending.wait(5)
                step("first")
                try:
                    check_view("/paper", "Open Research", ["Open Research", "新标签页"])
                    step("focus")
                    check_view("/paper", "Open Research", ["Open Research", "新标签页"], focused=True)
                finally:
                    server.release.set()
                titles = ["Open Research", "Coastal ecology"]
                check_view("/paper", titles[0], titles, focused=True)
                wait_for(lambda: "/loaded" in server.paths)
                ui.screenshot("background")
                assert set(server.study_cookies[0].split("; ")) == {"paper=retained", "session=short", "trial=active"}
                assert server.storage.get(timeout=5) == "/storage/study/seen/undefined/shared"
                assert server.paths.count("/asset") == 1 and "/loaded" in server.paths
                step("second")
                check_view("/study", titles[1], titles)
                wait_for(lambda: "/painted/study" in server.paths)
                ui.screenshot("switched")
                assert all(server.paths.count(path) == 1 for path in ["/paper", "/redirect", "/study"])
                step("details")
                details = [titles[0], "Methods"]
                check_view("/details", details[1], details, back=True, forward=False, reload=True)
                step("back")
                check_view("/study", titles[1], titles, forward=True)
                wait_for(lambda: server.paths.count("/painted/study") == 2)
                ui.screenshot("history")
                if len(server.study_cookies) > 1:
                    assert "trial=" not in server.study_cookies[-1]
                    assert server.storage.get(timeout=5) == "/storage/study/seen/seen/shared"
                step("first")
                check_view("/paper", titles[0], titles, back=False, forward=False)
                step("second")
                check_view("/study", titles[1], titles, forward=True)
                step("forward")
                check_view("/details", details[1], details, back=True, forward=False)
                count = server.paths.count("/details")
                step("reload")
                until = time.monotonic() + 4
                while server.paths.count("/details") == count:
                    assert time.monotonic() < until
                    time.sleep(0.05)
                check_view("/details", details[1], details, back=True, forward=False, reload=True)
                assert server.paths.count("/details") == count + 1
                assert server.paths.count("/paper") == 1
                step("first")
                check_view("/paper", titles[0], details)
                step("close_second")
                assert ui.event(5) == f"closed {second}"
                assert app.poll() is None
                check_view("/paper", titles[0], titles[:1])
                step("close")
            assert ui.event(5) == f"closed {first}"
            if not restart:
                assert app.poll() is None
                check_view("", None, [], back=False, forward=False, reload=False)
                ui.screenshot("closed")
                # Quit with two live pages, then restart the same profile.
                step("inline")
                live = opened(ui.event(3))
                check_view("/inline", "Index", ["Index"], back=False, forward=False)
                wait_for(lambda: "/painted/inline" in server.paths)
                step(f"article {live}")
                check_view("/inline#abstract", "Index", ["Index"], back=True, forward=False)
                step("back")
                check_view("/inline", "Index", ["Index"], back=False, forward=True)
                assert server.paths.count("/inline") == 1
                step("new")
                blank = opened(ui.event(3))
                assert live != blank
                observed.extend(helpers(app.pid))
                step("exit")
                assert {ui.event(5) for _ in range(2)} == {f"closed {live}", f"closed {blank}"}
            assert app.wait(timeout=10) == 0
            for _ in range(50):
                if not any(map(alive, observed)):
                    break
                time.sleep(0.1)
            assert not any(map(alive, observed))
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    assert not BACKGROUND
    probe("window")
    with tempfile.TemporaryDirectory(prefix="ai4ld-", dir=TEMP_ROOT) as root, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        home = Path(root) / "home"
        home.mkdir()
        server.pending = threading.Event()
        server.loading, server.release = threading.Event(), threading.Event()
        server.storage, server.study_cookies = Queue(), []
        server.paths, server.cookies, server.reports = [], [], Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            visit(home, server, False)
            visit(home, server, True)
            assert server.paths.count("/inline") == 1
            assert server.paths.count("/asset") == 1
        finally:
            server.shutdown()
            # macOS can still write preferences while rmtree walks Application Support.
            home.rename(Path(root) / "finished")
        assert server.cookies == [None, "paper=retained"]
        assert "/unmanaged" not in server.paths
    print("PASS", EVIDENCE)
