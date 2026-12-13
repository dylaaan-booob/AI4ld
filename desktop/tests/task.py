"""Task Pages against an isolated desktop-test host and a local origin."""
from browser import DESKTOP, EXE, EVIDENCE, capture
from host import compile_caller, wait_for, visible
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from queue import Queue
import json
import subprocess
import signal
import tempfile
import threading
import time


class Article(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        if self.path == "/pending":
            self.server.pending.set()
            assert self.server.release.wait(12)
            self.send_response(200)
            self.end_headers()
            return
        if self.path == "/start":
            self.send_response(302)
            self.send_header("Location", "/target")
            self.end_headers()
            return
        if self.path == "/target":
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(b"""<title>Field study</title>
                <style>body{font:20px system-ui;color:#23483e;margin:8%}</style>
                <button style="position:absolute;top:0;left:0;width:200px;height:75px"
                 onclick="window.sample='wrong';fetch('/clicked')">Next batch</button>
                <h1>Marine ecosystems</h1><p>Field study 2026</p>""")
            return
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(b"<title>Reading</title><h1>Research notes</h1>")


def milestone(work, name):
    timer = threading.Timer(12, work.kill)
    timer.start()
    try:
        for line in work.stdout:
            print(line.strip())
            if line.startswith(name + " "):
                return line.strip().split()[1:]
        raise AssertionError(name)
    finally:
        timer.cancel()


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
            args = [caller, "--ignored", "--exact", "immediate_task_navigation", "--nocapture"]
            result = subprocess.check_output(args, cwd=home, env=env, text=True, timeout=40)
            print(result)
            for line in result.splitlines():
                if line.startswith("fast "):
                    assert events.get(timeout=3) == "closed " + line.split()[1]
            assert server.paths.count("/fast") == 12
            args = [caller, "--ignored", "--exact", "task_caller", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    first, helper = milestone(work, "tasks")
                    milestone(work, "hold")
                    state = view()
                    assert state["focused"] and state["selected"] == "Reading"
                    time.sleep(0.2)
                    capture(app.pid, "task-background")
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/target"))
                    state = view()
                    assert "任务" in state["selected"] and "占用" in state["reason"]
                    assert not state["reload"]
                    for step_name in ("reload", "open", "close", f"article {first}"):
                        step(step_name)
                    time.sleep(0.25)
                    capture(app.pid, "task-held")
                    held = view()
                    assert "占用" in held["reason"] and held["address"].endswith("/target")
                    assert "/clicked" not in server.paths and server.paths.count("/target") == 1
                    step("first")
                    wait_for(lambda: view().get("selected") == "Reading")
                    step("focus")
                    assert view()["focused"]
                    step("hide")
                    wait_for(lambda: not visible(app.pid))
                    print(work.communicate("\n", timeout=12)[0])
                    assert work.returncode == 0
                    assert not visible(app.pid) and server.paths.count("/target") == 3
                    subprocess.run([EXE], env=env, cwd=home, check=True, timeout=10)
                    wait_for(lambda: visible(app.pid))
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {events.get(timeout=5), events.get(timeout=5)} == {
                f"closed {first}", f"closed {helper}"}
            state = view()
            assert state["focused"] and state["tabs"] == ["Reading"]
            for managed in (False, True):
                server.pending.clear()
                server.release.clear()
                args = [caller, "--ignored", "--exact", "task_interrupt", "--nocapture"]
                with subprocess.Popen(args, cwd=home, stdout=subprocess.PIPE, text=True,
                                      env={**env, **({"MANAGED": "1"} if managed else {})}) as work:
                    try:
                        assert server.pending.wait(10)
                        time.sleep(5.2 if managed else 0.2)
                        work.send_signal(signal.SIGINT)
                        (current, mode) = milestone(work, "cancel")
                        assert mode == str(managed).lower()
                        server.release.set()
                        assert events.get(timeout=4) == f"late {current}"
                        assert events.get(timeout=4) == f"closed {current}"
                        assert work.wait(timeout=4) == 0
                        assert view()["selected"] == "Reading"
                    finally:
                        server.release.set()
                        if work.poll() is None:
                            work.kill()
            assert server.paths.count("/pending") == 2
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
        http.pending, http.release = threading.Event(), threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
