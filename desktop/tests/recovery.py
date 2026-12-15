"""Main-frame network recovery in an isolated desktop-test bundle."""
from browser import check_native_headers, probe, TEMP_ROOT, BACKGROUND, CALLER, desktop, EVIDENCE, paint_signal
from host import wait_for, visible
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
        if self.path in ("/study", "/article", "/second-hop", "/destination"):
            self.server.identities[self.path] = self.headers
        counts = self.server.counts
        counts[self.path] += 1
        print(self.command, self.path, counts[self.path], flush=True)
        if self.path in ("/first-hop", "/second-hop"):
            self.send_response(302)
            target = "localhost:{}/second-hop" if self.path == "/first-hop" else "127.0.0.1:{}/destination"
            self.send_header("Location", "http://" + target.format(self.server.server_port))
            self.end_headers()
            return
        codes = {"/study": 201, "/article": 202, "/destination": 403, "/updated": 404, "/unobserved": 410}
        if self.path in codes or self.path == "/child":
            self.send_response(codes.get(self.path, 200))
            if self.path in ("/child", "/article", "/unobserved"):
                self.send_header("CF-MitIGATED", "challenge")
            if self.path in ("/updated", "/study"):
                self.send_header("cf-mitigated", "challenge")
                self.send_header("cf-mitigated", "unknown" if self.path == "/updated" else "")
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            if self.path == "/child":
                self.wfile.write(b"<main>Frame</main>")
                return
            self.wfile.write(b"<title>Reading</title><iframe src='/child'></iframe><img src='/offline'>")
            return
        if self.path == "/offline":
            return
        if self.path == "/slow":
            self.connection.settimeout(2)
            if not self.connection.recv(1):
                self.server.stopped.set()
            return
        now = time.monotonic()
        times = self.server.times.setdefault(self.path, [])
        times.append(now - self.server.start)
        if (self.path == "/empty" and times[-1] - times[0] < .35
                or self.path == "/one-use?code=sample"):
            return
        if self.path in ("/limited", "/busy", "/backoff-limit"):
            self.send_response(503 if self.path == "/busy" else 429)
            self.send_header("Retry-After", "2" if self.path == "/backoff-limit" else "1")
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<title>Temporarily unavailable</title>")
            return
        if self.path == "/invalid":
            self.send_response(302)
            self.send_header("Location", "https://[")
            self.end_headers()
            return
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
                or self.path in {"/recover", "/next", "/backoff"} and times[-1] - times[0] < .35):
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
        if self.path == "/recover" and not BACKGROUND:
            self.wfile.write(paint_signal())


def visit(home, server, caller):
    env = dict(AI4LD_TEST_NAVIGATION="1", PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with desktop(home, env) as ui:
        app = ui.app
        if BACKGROUND:
            subprocess.run([caller, "--ignored", "--exact", "main_document", "--nocapture"],
                           cwd=home, env=env, check=True, timeout=15)
            for path in ("/study", "/article", "/first-hop", "/second-hop", "/destination", "/updated", "/unobserved", "/reordered"):
                assert server.counts[path] == 1, server.counts
            for path in ("/study", "/article", "/second-hop", "/destination"):
                check_native_headers(path, server.identities[path])
        args = [caller, "--ignored", "--exact", "navigation_recovery", "--nocapture"]
        with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as work:
            try:
                milestone(work, "recovered")
                assert 2 <= server.counts["/recover"] <= 4, server.counts
                if not BACKGROUND:
                    ui.step("first")
                    wait_for(lambda: ui.view()["address"] == env["AI4LD_TEST_URL"] + "/recover")
                    wait_for(lambda: server.counts["/painted/recover"] == 1)
                    ui.screenshot("recovery")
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
                assert server.counts["/limited-once"] == server.counts["/too-late"] == 0
                assert server.counts["/cancel-cooldown"] == 0
                assert server.counts["/limited"] == server.counts["/busy"] == 1
                assert server.times["/other-site"][0] < server.times["/busy"][0]
                for first, second in (("/limited", "/busy"), ("/busy", "/exhausted")):
                    assert server.times[second][0] - server.times[first][0] >= .99, server.times
                assert server.times["/backoff"][-1] - server.times["/backoff-limit"][0] >= 1.99, server.times
                assert server.counts["/invalid"] == 1
                assert 1 <= server.counts["/one-use?code=sample"] <= 3
                for path in ("/recover", "/empty", "/exhausted", "/next"):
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
        events = ui.remaining_events()
        if BACKGROUND:
            assert "late response and commit after load" in events
        requests = [line.split() for line in events if line.startswith("document ")]
        docs = Counter(path for _, _, path, _ in requests)
        def loaders(path):
            return [loader for _, _, p, loader in requests if p == path]
        assert loaders("/redirect") == loaders("/token")
        for path in ("/callback-once", "/submit-once", "/token", "/redirect", "/callback", "/unknown", "/submit", "/deadline", "/slow"):
            assert docs[path] == 1, docs
        assert events.count("host retry /backoff") == 1
        assert docs["/backoff"] == 2, docs
        assert docs["/invalid"] == docs["/one-use"] == 1, docs
        for path in ("/recover", "/empty", "/exhausted", "/next"):
            assert docs[path] == 2, docs
        assert docs["/replace-failed"] == docs["/replace"] == 2, docs
        assert docs["/cancel"] == 1, docs
        assert "closed " + page in events
        assert "late error after replacement " + loaders("/replace")[0] in events
        assert "late error after close " + loaders("/cancel")[0] in events


if __name__ == "__main__":
    probe("window")
    with tempfile.TemporaryDirectory(prefix="recovery-", dir=TEMP_ROOT) as root, \
            ThreadingHTTPServer(("127.0.0.1", 0), Origin) as http:
        home = Path(root) / "home"
        home.mkdir()
        http.stopped = threading.Event()
        http.replace = threading.Event()
        http.times = {}
        http.start = time.monotonic()
        http.counts = Counter()
        http.identities = {}
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(home, http, CALLER)
        finally:
            http.shutdown()
            # Like browser.py, move the finished profile away from the path
            # where macOS can still publish preferences during cleanup.
            home.rename(Path(root) / "finished")
            print(http.times)
    print("PASS", EVIDENCE)
