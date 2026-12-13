"""Service page retention in an isolated desktop-test host."""
from browser import DESKTOP, EXE, EVIDENCE, capture
from host import compile_caller, wait_for
from popup import Article
from task import milestone
from http.server import ThreadingHTTPServer
from pathlib import Path
from queue import Queue
import json
import subprocess
import tempfile
import threading


class Controls(Article):
    def do_GET(self):
        if self.path == "/wait":
            self.server.pending.set()
            assert self.server.release.wait(10)
        if self.path == "/saved":
            self.server.cookies.append(self.headers.get("Cookie"))
            self.send_response(200)
            self.send_header("Set-Cookie", "sample=retained; Path=/; Max-Age=3600; HttpOnly")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(b"<title>Observations</title>")
            return
        if self.path != "/control":
            return super().do_GET()
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"""<title>Field observations</title>
            <style>body{font:20px system-ui;color:#23483e;margin:8%}</style>
            <script>window.clicks=0</script>
            <button style="position:absolute;top:0;left:0;width:200px;height:75px"
                onclick="window.clicks++;fetch('/clicked')">Next batch</button>
            <h1>Marine ecosystems</h1><p>Field study 2026</p>
            <script>fetch('/ready')</script>""")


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
            args = [caller, "--ignored", "--exact", "service_page", "--nocapture"]
            result = subprocess.check_output(args, cwd=home, env=env, text=True, timeout=15)
            print(result)
            [target] = [s.split()[1] for s in result.splitlines() if s.startswith("released ")]
            assert events.get(timeout=5) == f"closed {target}"
            assert server.paths.count("/paper") == 1
            assert view()["tabs"] == []
            args = [caller, "--ignored", "--exact", "service_popup", "--nocapture"]
            result = subprocess.check_output(args, cwd=home, env=env, text=True, timeout=15)
            print(result)
            ids = [i for line in result.splitlines() if line.startswith(("popup ", "closed "))
                   for i in line.split()[1:]]
            assert len(set(ids)) == 6
            assert {events.get(timeout=5) for _ in ids} == {f"closed {i}" for i in ids}
            assert server.paths.count("/target") == 1
            assert view()["tabs"] == []
            args = [caller, "--ignored", "--exact", "service_control", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    [target] = milestone(work, "idle")
                    step("first")
                    wait_for(lambda: view()["reload"])
                    step(f"article {target}")
                    wait_for(lambda: "/clicked" in server.paths)
                    print("", file=work.stdin, flush=True)
                    milestone(work, "held")
                    wait_for(lambda: "占用" in view()["reason"])
                    assert not view()["reload"]
                    for action in ("reload", "open", "close", f"article {target}"):
                        step(action)
                    capture(app.pid, "service-held")
                    assert view()["address"].endswith("/control")
                    print("", file=work.stdin, flush=True)
                    milestone(work, "idle")
                    wait_for(lambda: view()["reload"])
                    capture(app.pid, "service-idle")
                    assert server.paths.count("/clicked") == server.paths.count("/control") == 1
                    step("reload")
                    wait_for(lambda: server.paths.count("/ready") == 2)
                    print("", file=work.stdin, flush=True)
                    milestone(work, "refreshed")
                    step("close")
                    assert events.get(timeout=5) == f"closed {target}"
                    print(work.communicate("\n", timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            args = [caller, "--ignored", "--exact", "service_cancel", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    [target] = milestone(work, "waiting")
                    assert server.pending.wait(5)
                    print("", file=work.stdin, flush=True)
                    milestone(work, "cancelling")
                    server.release.set()
                    print(work.communicate(timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    server.release.set()
                    if work.poll() is None:
                        work.kill()
            assert server.paths.count("/cancel") == 2
            assert events.get(timeout=5) == f"late {target}"
            assert events.get(timeout=5) == f"closed {target}"
            args = [caller, "--ignored", "--exact", "service_restart", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    [saved] = milestone(work, "restart")
                    step("exit")
                    assert app.wait(timeout=10) == 0
                    assert events.get(timeout=5) == f"closed {saved}"
                    with subprocess.Popen([EXE], cwd=home, env=env, stdin=subprocess.PIPE,
                                          stdout=subprocess.PIPE, text=True) as restarted:
                        try:
                            print("restart", restarted.pid)
                            assert {restarted.stdout.readline().strip() for _ in range(2)} == {
                                "ui loaded", "context initialized"}
                            assert len(server.cookies) == 1
                            print(work.communicate("\n", timeout=10)[0])
                            assert work.returncode == 0
                            assert server.cookies[-1] == "sample=retained"
                            print("exit", file=restarted.stdin, flush=True)
                            assert restarted.wait(timeout=10) == 0
                            assert restarted.stdout.readline().startswith("closed ")
                        finally:
                            if restarted.poll() is None:
                                restarted.kill()
                finally:
                    if work.poll() is None:
                        work.kill()
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="service-", dir="/tmp") as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Controls) as http:
        http.paths = []
        http.cookies = []
        http.pending, http.release = threading.Event(), threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
