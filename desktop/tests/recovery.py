"""Main-frame network recovery in an isolated desktop-test bundle."""
from browser import TEMP_ROOT, MODE, DESKTOP, LAUNCH, EVIDENCE, Desktop, paint_signal
from host import compile_caller, wait_for, visible
from task import milestone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from collections import Counter
import socket
import struct
import subprocess
import tempfile
import threading
import time


class Origin(BaseHTTPRequestHandler):
    def do_POST(self):
        assert self.path in {"/submit", "/submit-once"}
        assert self.rfile.read(int(self.headers["Content-Length"])) == b"article=42"
        self.do_GET()

    def do_GET(self):
        counts = self.server.counts
        counts[self.path] += 1
        print(self.command, self.path, counts[self.path], flush=True)
        if self.path == "/slow":
            self.connection.settimeout(2)
            if not self.connection.recv(1):
                self.server.stopped.set()
            return
        now = time.monotonic()
        times = self.server.times.setdefault(self.path, [])
        times.append(now - self.server.start)
        if self.path in {"/callback-once", "/submit-once"}:
            self.send_response(200)
            self.send_header("Content-Length", "8")
            self.send_header("Content-Length", "4")
            self.end_headers()
            return
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/token")
            self.end_headers()
            return
        if (self.path in {"/replace-failed", "/cancel"}
                or self.path == "/replace" and not self.server.replace.is_set()
                or self.path in {"/exhausted", "/deadline", "/token", "/callback", "/unknown", "/submit"}
                or self.path in {"/recover", "/next"} and times[-1] - times[0] < .35):
            self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            self.connection.close()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.path in {"/form", "/form-once"}:
            action = self.path.replace("form", "submit")
            self.wfile.write(f"""<form action="{action}" method="post"><input name="article" value="42"></form>""".encode())
            return
        if self.path == "/entry":
            self.wfile.write(b"""<button onclick="window.access=fetch('/choose').then(r=>r.text())">Open</button>""")
            return
        if self.path == "/choose":
            self.wfile.write(b"/next")
            return
        self.wfile.write(b"""<title>Field observations</title>
            <style>body{margin:8%;font:18px system-ui;color:#20453f}</style>
            <h1>Field observations</h1><hr><p>Tidal cycles in coastal wetlands</p>""")
        if self.path == "/recover" and MODE != "background":
            self.wfile.write(paint_signal())


def visit(home, server, caller):
    env = dict(AI4LD_TEST_NAVIGATION="1", PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with subprocess.Popen(LAUNCH, cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as app:
        print("host", app.pid, flush=True)
        try:
            ui = Desktop(app)
            args = [caller, "--ignored", "--exact", "navigation_recovery", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    milestone(work, "recovered")
                    assert 2 <= server.counts["/recover"] <= 4, server.counts
                    if MODE != "background":
                        ui.step("first")
                        wait_for(lambda: ui.view()["address"] == env["AI4LD_TEST_URL"] + "/recover")
                        wait_for(lambda: server.counts["/painted/recover"] == 1)
                        ui.screenshot("recovery")
                        if MODE == "foreground":
                            ui.step("hide")
                            wait_for(lambda: not visible(app.pid))
                    print("", file=work.stdin, flush=True)
                    for expected in ("replace-failed", "replace"):
                        page, path = milestone(work, "swap")
                        assert path == expected
                        if path == "replace":
                            server.replace.set()
                        ui.step(f"swap {page}")
                    print(work.communicate(timeout=10)[0])
                    assert work.returncode == 0
                    assert 2 <= server.counts["/exhausted"] <= 6, server.counts
                    assert server.counts["/entry"] == server.counts["/choose"] == 1
                    for path in ("/recover", "/exhausted", "/next"):
                        times = server.times[path]
                        assert sum(b-a >= .4 for a, b in zip(times, times[1:])) == 1, times
                    assert server.counts["/redirect"] == server.counts["/form"] == 1
                    assert server.counts["/callback-once"] == server.counts["/submit-once"] == 1
                    for path in ("/token", "/callback", "/unknown", "/submit"):
                        assert 1 <= server.counts[path] <= 3, server.counts
                        assert max(server.times[path]) - min(server.times[path]) < .4
                    assert server.counts["/expired"] == 0
                    assert 1 <= server.counts["/deadline"] <= 3
                    assert server.counts["/slow"] == 1 and server.stopped.wait(2)
                finally:
                    if work.poll() is None:
                        work.kill()
            ui.step("exit")
            assert app.wait(timeout=10) == 0
            ui.reader.join(timeout=5)
            assert not ui.reader.is_alive()
            events = [ui.event() for _ in range(ui.events.qsize())]
            requests = [line.split() for line in events if line.startswith("document ")]
            docs = Counter(path for _, _, path, _ in requests)
            def loaders(path):
                return [loader for _, _, p, loader in requests if p == path]
            assert loaders("/redirect") == loaders("/token")
            for path in ("/callback-once", "/submit-once", "/token", "/redirect", "/callback", "/unknown", "/submit", "/deadline", "/slow"):
                assert docs[path] == 1, docs
            for path in ("/recover", "/exhausted", "/next"):
                assert docs[path] == 2, docs
            assert docs["/replace-failed"] == docs["/replace"] == 2, docs
            assert docs["/cancel"] == 1, docs
            assert "closed " + page in events
            assert "late error after replacement " + loaders("/replace")[0] in events
            assert "late error after close " + loaders("/cancel")[0] in events
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="recovery-", dir=TEMP_ROOT) as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Origin) as http:
        http.stopped = threading.Event()
        http.replace = threading.Event()
        http.times = {}
        http.start = time.monotonic()
        http.counts = Counter()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
            print(http.times)
    print("PASS", EVIDENCE)
