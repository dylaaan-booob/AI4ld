"""Native popup ownership against an isolated desktop-test host and a local origin."""
from browser import probe, TEMP_ROOT, BACKGROUND, CALLER, desktop, EVIDENCE, helpers, paint_signal
from host import wait_for
from task import milestone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
import threading


class Article(BaseHTTPRequestHandler):
    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.forms.append((self.path, data, self.headers.get("Cookie")))
        self.send_response(303)
        self.send_header("Location", "/result")
        self.end_headers()

    def do_GET(self):
        self.server.paths.append(self.path)
        if self.path == "/capture-ready":
            self.send_response(204 if self.server.capture.wait(12) else 408)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        if self.path == "/entry":
            self.send_header("Set-Cookie", "sample=shared; Path=/; HttpOnly")
        self.end_headers()
        if self.path == "/entry":
            self.wfile.write(b"""<title>Entry</title><input type="file"><iframe src="/form"></iframe>
                <a href="/link" target="_blank">Reference</a>""")
        elif self.path == "/form":
            self.wfile.write(b"""<form method="post" action="/submit" target="_blank" rel="opener">
                <input name="q" value="one & two"></form>""")
        elif self.path in ("/result", "/nested"):
            self.wfile.write(b"""<title>Archive</title><script>
                window.ipc?.postMessage("isolation fixture");
                fetch('/bridge?available=' + !!(window.__TAURI__ || window.__TAURI_INTERNALS__));
                </script>""")
            if self.path == "/result":
                self.wfile.write(b'<iframe src="/nested"></iframe>')
        else:
            title = {"/target": "Study", "/link": "Reference", "/blank": "Methods"}.get(
                self.path, "Reading")
            self.wfile.write(f"<title>{title}</title><h1>Research notes</h1>".encode())
            if self.path == "/paper" and BACKGROUND:
                self.wfile.write(b"""<script>window.open('/unmanaged')</script>
                    <a style="position:absolute;inset:0;z-index:2" href="/link" target="_blank"
                       onclick="this.hidden=true;fetch('/clicked')">Reference</a>
                    <button style="position:absolute;inset:0;z-index:1"
                       onclick="window.open('/target')">Open</button>""")
            if self.path == "/paper" and not BACKGROUND:
                if hasattr(self.server, "capture"):
                    # A paint from the first visit says nothing about the view
                    # after switching back and opening the child browsers.
                    self.wfile.write(b"""<script>
                        fetch('/capture-ready').then(r => {
                          if (r.ok) requestAnimationFrame(() => requestAnimationFrame(() => {
                            const h = document.querySelector('h1');
                            if (!document.hidden && h.innerText === 'Research notes' && h.offsetHeight)
                              fetch('/painted/paper');
                          }));
                        });
                    </script>""")
                else:
                    self.wfile.write(paint_signal())


def visit(home, server, caller):
    env = dict(AI4LD_TEST_DELAY_CLOSE="1", PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with desktop(home, env) as ui:
        app = ui.app
        step, view = ui.step, ui.view
        step("open")
        page = ui.event(5)
        assert page.startswith("isolated contexts ")
        wait_for(lambda: view().get("selected") == "Reading")
        if not BACKGROUND:
            step("focus")
            assert view()["focused"]
            args = [caller, "--ignored", "--exact", "native_popup", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    [opener] = milestone(work, "choose")
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/entry"))
                    print("", file=work.stdin, flush=True)
                    assert ui.event(4) == "chooser pending"
                    assert ui.event(5).startswith(f"aborted {opener} ")
                    assert ui.event(5) == "chooser dismissed"
                    step("first")
                    wait_for(lambda: view().get("selected") == "Reading")
                    step("focus")
                    assert view()["focused"]
                    print("", file=work.stdin, flush=True)
                    ids = milestone(work, "popup")
                    assert "/abort" not in server.paths
                    assert {ui.event(4), ui.event(4)} == {
                        "discarded main", "discarded frame"}
                    wait_for(lambda: server.paths.count("/bridge?available=false") == 2)
                    state = view()
                    assert state["focused"] and state["selected"] == "Reading"
                    assert len(state["tabs"]) == len(ids) + 1
                    helpers(app.pid)
                    assert "/painted/paper" not in server.paths
                    server.capture.set()
                    wait_for(lambda: "/painted/paper" in server.paths)
                    ui.screenshot("popup")
                    print(work.communicate("\n", timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {ui.event(4) for _ in ids} == {f"closed {i}" for i in ids}
            assert server.forms == [("/submit", b"q=one+%26+two", "sample=shared")]
            print("POST", server.forms)
            for path in ("/target", "/link", "/blank", "/result", "/nested"):
                assert server.paths.count(path) == 1
            wait_for(lambda: view()["tabs"] == ["Reading"])
            assert "/orphan" not in server.paths
        if BACKGROUND:
            args = [caller, "--ignored", "--exact", "cancel_during_popup_creation", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdout=subprocess.PIPE) as work:
                try:
                    [source] = milestone(work, "cancelling")
                    event, old, late = ui.event(3).split()
                    assert (event, old) == ("created-after-cancel", source)
                    step("release_closes")
                    print(work.communicate(timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {ui.event(4), ui.event(4)} == {
                "closed " + source, "closed " + late}
            assert server.paths.count("/late") <= 1
            wait_for(lambda: view()["tabs"] == ["Reading"])
            for path, title in (("/link", "Reference"), ("/target", "Study")):
                step(f"article {page.split()[-1]}")
                wait_for(lambda: "/clicked" in server.paths)
                wait_for(lambda: view().get("selected") == title)
                assert view()["tabs"] == ["Reading", title] and server.paths.count(path) == 1
                step("close")
                assert ui.event(4).startswith("closed ")
                wait_for(lambda: view().get("selected") == "Reading")
            assert "/unmanaged" not in server.paths
        step("exit")
        assert app.wait(timeout=10) == 0
        assert ui.event(3) == "closed " + page.split()[-1]


if __name__ == "__main__":
    probe("window")
    with tempfile.TemporaryDirectory(prefix="tasks-", dir=TEMP_ROOT) as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Article) as http:
        http.paths = []
        http.forms = []
        http.capture = threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, CALLER)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
