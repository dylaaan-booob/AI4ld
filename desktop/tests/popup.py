"""Native popup ownership against an isolated desktop-test host and a local origin."""
from browser import DESKTOP, EXE, EVIDENCE, capture, helpers
from host import compile_caller, wait_for
from task import milestone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Queue
import json
import subprocess
import tempfile
import threading
import time


class Article(BaseHTTPRequestHandler):
    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.forms.append((self.path, data, self.headers.get("Cookie")))
        self.send_response(303)
        self.send_header("Location", "/result")
        self.end_headers()

    def do_GET(self):
        self.server.paths.append(self.path)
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


def visit(home, server, caller):
    env = dict(AI4LD_TEST_DELAY_CLOSE="1", PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with subprocess.Popen([EXE], cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as app:
        print("host", app.pid)
        events = Queue()

        def receive():
            for line in app.stdout:
                print(line.strip())
                events.put(line.strip())
        threading.Thread(target=receive, daemon=True).start()

        def step(name):
            print(name, file=app.stdin, flush=True)

        def view():
            step("view")
            line = events.get(timeout=5)
            assert line.startswith("view "), line
            return json.loads(line[5:])

        try:
            assert {events.get(timeout=10), events.get(timeout=10)} == {
                "ui loaded", "context initialized"}
            step("open")
            page = events.get(timeout=5)
            assert page.startswith("isolated contexts ")
            wait_for(lambda: view().get("selected") == "Reading")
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
                    assert events.get(timeout=4) == "chooser pending"
                    assert events.get(timeout=5).startswith(f"aborted {opener} ")
                    assert events.get(timeout=5) == "chooser dismissed"
                    step("first")
                    wait_for(lambda: view().get("selected") == "Reading")
                    step("focus")
                    assert view()["focused"]
                    print("", file=work.stdin, flush=True)
                    ids = milestone(work, "popup")
                    assert "/abort" not in server.paths
                    assert {events.get(timeout=4), events.get(timeout=4)} == {
                        "discarded main", "discarded frame"}
                    wait_for(lambda: server.paths.count("/bridge?available=false") == 2)
                    state = view()
                    assert state["focused"] and state["selected"] == "Reading"
                    assert len(state["tabs"]) == len(ids) + 1
                    helpers(app.pid)
                    time.sleep(0.1)
                    capture(app.pid, "popup")
                    print(work.communicate("\n", timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {events.get(timeout=4) for _ in ids} == {f"closed {i}" for i in ids}
            assert server.forms == [("/submit", b"q=one+%26+two", "sample=shared")]
            print("POST", server.forms)
            for path in ("/target", "/link", "/blank", "/result", "/nested"):
                assert server.paths.count(path) == 1
            assert view()["tabs"] == ["Reading"]
            assert "/orphan" not in server.paths
            args = [caller, "--ignored", "--exact", "cancel_during_popup_creation", "--nocapture"]
            result = subprocess.check_output(args, cwd=home, env=env, text=True, timeout=10)
            print(result)
            [source] = [s.split()[1] for s in result.splitlines() if s.startswith("cancelled ")]
            event, old, late = events.get(timeout=3).split()
            assert (event, old) == ("created-after-cancel", source)
            assert {events.get(timeout=4), events.get(timeout=4)} == {
                "closed " + source, "closed " + late}
            assert server.paths.count("/late") <= 1
            assert view()["tabs"] == ["Reading"]
            step("exit")
            assert app.wait(timeout=10) == 0
            assert events.get(timeout=3) == "closed " + page.split()[-1]
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="tasks-", dir="/tmp") as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Article) as http:
        http.paths = []
        http.forms = []
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
