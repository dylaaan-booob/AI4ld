"""Run on an Apple Silicon desktop against a desktop-test bundle."""
import ctypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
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
EVIDENCE = DESKTOP / "src-tauri/target/browser"
SANDBOX = ctypes.CDLL("/usr/lib/libsandbox.dylib").sandbox_check


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        path = urlsplit(self.path).path
        cookie = self.headers.get("Cookie")
        self.server.paths.append(path)
        if path == "/paper":
            self.server.cookies.append(cookie)
        if path.startswith("/check/"):
            self.server.reports.put(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        if path == "/paper":
            self.send_header("Set-Cookie", "paper=retained; Max-Age=3600; Path=/")
        self.end_headers()
        if path in {"/paper", "/frame"}:
            self.wfile.write(SAMPLE.encode())


SAMPLE = """<!doctype html><meta charset="utf-8"><title>Open Research</title>
<style>body{margin:8% 10%;font:18px system-ui;color:#173637}
h1{font:600 42px/1.2 Georgia}iframe{border:0;width:100%}p{color:#287066}</style>
<body><script>
const role = top === self ? "paper" : "frame";
if (role === "paper") {
  document.body.insertAdjacentHTML("beforeend",
    '<p>Open Research　 /　 2026</p><h1>Light and the changing seasons</h1><hr><iframe src="/frame"></iframe>');
} else {
  window.open("/unmanaged", "_blank");
  document.body.insertAdjacentHTML("beforeend","<p>Supplementary material</p>Observations from the northern hemisphere");
}
const bridge = !!(window.__TAURI_INTERNALS__ || window.__TAURI__);
window.ipc?.postMessage("isolation fixture");
fetch("/check/" + role + "?bridge=" + bridge);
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


def capture(pid, name):
    window = subprocess.check_output([EVIDENCE / "window", str(pid)], text=True).strip()
    subprocess.run(["screencapture", "-x", "-o", "-l", window, EVIDENCE / f"{name}.png"], check=True)


def visit(home, server, restart):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    with subprocess.Popen([EXE], env=env, cwd=home, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as app:
        print("host", app.pid)
        events = Queue()
        def receive():
            for line in app.stdout:
                print(line.strip())
                events.put(line.strip())
        threading.Thread(target=receive, daemon=True).start()
        def step(name):
            print(name, file=app.stdin, flush=True)

        try:
            assert {events.get(timeout=15) for _ in range(2)} == {"ui loaded", "context initialized"}
            assert server.paths.count("/paper") == int(restart)
            step("open")
            assert {server.reports.get(timeout=10) for _ in range(2)} == {
                "/check/paper?bridge=false", "/check/frame?bridge=false"
            }
            observed = helpers(app.pid)
            assert server.cookies[-1] == ("paper=retained" if restart else None)
            time.sleep(0.4)
            capture(app.pid, "reopened" if restart else "page")
            assert {events.get(timeout=3) for _ in range(3)} == {
                "isolated contexts", "discarded main", "discarded frame"
            }
            if restart:
                step("fail")
                time.sleep(0.6)
                capture(app.pid, "failure")
                step("exit_on_failure")
            else:
                step("close")
            assert events.get(timeout=5).startswith("closed ")
            if not restart:
                assert app.poll() is None
                time.sleep(0.4)
                capture(app.pid, "closed")
                step("exit")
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
    EVIDENCE.mkdir(exist_ok=True)
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="ai4ld-", dir="/tmp") as root, ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        home = Path(root) / "home"
        home.mkdir()
        server.paths, server.cookies, server.reports = [], [], Queue()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            visit(home, server, False)
            visit(home, server, True)
        finally:
            server.shutdown()
            # macOS can still write preferences while rmtree walks Application Support.
            home.rename(Path(root) / "finished")
        assert server.cookies == [None, "paper=retained"]
        assert "/unmanaged" not in server.paths
    print("PASS", EVIDENCE)
