"""Measure the isolated desktop host and its CEF children with synthetic pages."""
from browser import DESKTOP, EXE, EVIDENCE, capture
from host import compile_caller, wait_for
from service import Controls
from intervention import Article as Intervention
from task import milestone
from http.server import ThreadingHTTPServer
from pathlib import Path
from queue import Queue
import json
import subprocess
import tempfile
import threading
import time


class Sample(Controls):
    def do_GET(self):
        if self.path == "/popup":
            return Intervention.do_GET(self)
        super().do_GET()


def measure(pid, stage):
    time.sleep(0.2)
    rows = subprocess.check_output(["ps", "-ax", "-o", "pid=,ppid=,rss=,command="], text=True)
    processes = [line.split(maxsplit=3) for line in rows.splitlines()]
    group = [p for p in processes if p[0] == str(pid) or p[1] == str(pid)]
    renderers = sum("--type=renderer" in p[3] for p in group)
    rss = sum(int(p[2]) for p in group) / 1024
    print(stage, len(group), "processes", renderers, "renderers", round(rss), "MiB RSS")


def visit(home, server, caller):
    env = dict(AI4LD_TEST_CAPACITY="1", AI4LD_TEST_DELAY_CLOSE="1", PATH="/usr/bin:/bin", HOME=home,
               CFFIXED_USER_HOME=home, TMPDIR=home,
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
            measure(app.pid, "empty")
            step("open")
            assert events.get(timeout=5).startswith("isolated contexts ")
            wait_for(lambda: view().get("selected") == "Reading")
            args = [caller, "--ignored", "--exact", "capacity::mixed_pages", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    assert milestone(work, "sample") == ["entry"]
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/entry"))
                    print("", file=work.stdin, flush=True)
                    assert milestone(work, "sample") == ["chooser"]
                    assert events.get(timeout=5) == "chooser pending"
                    print("", file=work.stdin, flush=True)
                    assert milestone(work, "sample") == ["aborted"]
                    assert events.get(timeout=5).startswith("aborted ")
                    assert events.get(timeout=5).startswith("duplicate abort ")
                    assert events.get(timeout=5) == "chooser dismissed"
                    assert "/abort" not in server.paths
                    step("first")
                    wait_for(lambda: view()["address"].endswith("/paper"))
                    print("", file=work.stdin, flush=True)
                    for stage, count in [("retained", 6), ("ordinary", 10), ("full", 12)]:
                        name, *ids = milestone(work, "sample")
                        assert name == stage
                        measure(app.pid, stage)
                        state = view()
                        assert len(state["tabs"]) == count and state["selected"] == "Reading"
                        if stage == "retained":
                            step("new")
                            wait_for(lambda: "用户页和服务页" in view()["reason"])
                            assert len(view()["tabs"]) == 6
                        if stage == "full":
                            assert len(state["requests"]) == 2
                            step("present")
                            wait_for(lambda: view()["address"].endswith("/popup"))
                            wait_for(lambda: "/painted/popup" in server.paths)
                            step("article " + ids[0])
                            wait_for(lambda: "/manual" in server.paths or "弹窗容量不足" in view()["requests"][0])
                            assert "/manual" not in server.paths
                            capture(app.pid, "capacity")
                            step("hide")
                        print("", file=work.stdin, flush=True)
                    assert milestone(work, "sample") == ["waiting"]
                    assert server.pending.wait(5)
                    closed = [events.get(timeout=5) for _ in range(2)]
                    assert len(set(closed)) == 2 and all(line.startswith("closed ") for line in closed)
                    print("", file=work.stdin, flush=True)
                    assert milestone(work, "sample") == ["closing"]
                    server.release.set()
                    assert events.get(timeout=5) == "late " + ids[0]
                    print(work.communicate("\n", timeout=10)[0])
                    assert events.get(timeout=5) == "closed " + ids[0]
                    assert work.returncode == 0
                finally:
                    server.release.set()
                    if work.poll() is None:
                        work.kill()
            for path in ("/a", "/b"):
                assert server.paths.count(path) == 1
            assert "/overflow" not in server.paths
            step("exit")
            assert app.wait(timeout=10) == 0
            remaining = [events.get(timeout=5) for _ in range(10)]
            assert len(set(remaining)) == 10 and all(line.startswith("closed ") for line in remaining)
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="capacity-", dir="/tmp") as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Sample) as http:
        http.paths = []
        http.pending, http.release = threading.Event(), threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
