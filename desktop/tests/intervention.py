"""An isolated business caller and the actual CEF host, without a research CLI."""

from browser import DESKTOP, EXE, EVIDENCE, capture
from host import compile_caller, wait_for, visible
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
    def do_GET(self):
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        title = {"/entry": "Archive", "/popup": "Access", "/manual": "Supplement"}.get(
            self.path, "Reading"
        )
        action = (
            "window.open('/manual')"
            if self.path == "/popup"
            else "window.done=true;fetch('/confirmed/'+token)"
        )
        if self.path == "/reload":
            action = "location.href='/landing'"
        ready = """
            requestAnimationFrame(() => requestAnimationFrame(() => {
              if (document.elementFromPoint(60,50)?.tagName==='BUTTON') fetch('/painted'+location.pathname)
            }))
        """
        self.wfile.write(
            f"""<!doctype html><title>{title}</title>
            <style>body{{margin:24px;font:18px system-ui;color:#173637}}
            button{{padding:16px;font:inherit}} h1{{font:40px Georgia}}</style>
            <button onclick="{action}">Confirm</button>
            <h1>{title}</h1><p></p><script>window.token=crypto.randomUUID();
            document.querySelector('p').textContent=token;{ready}</script>""".encode()
        )


def visit(home, server, caller):
    env = dict(
        PATH="/usr/bin:/bin",
        HOME=home,
        CFFIXED_USER_HOME=home,
        TMPDIR=home,
        AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper",
    )
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with subprocess.Popen(
        [EXE], cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as app:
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
                "ui loaded",
                "context initialized",
            }
            step("open")
            page = events.get(timeout=5)
            assert page.startswith("isolated contexts ")
            wait_for(lambda: view().get("selected") == "Reading")
            step("focus")
            assert view()["focused"]
            args = [caller, "--ignored", "--exact", "intervention", "--nocapture"]
            with subprocess.Popen(
                args, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
            ) as work:
                try:
                    entry, opener, popup = milestone(work, "pending")
                    wait_for(lambda: len(view()["requests"]) == 2)
                    state = view()
                    assert state["focused"] and state["selected"] == "Reading"
                    assert len(state["requests"]) == 2 and "补充材料" in state["requests"][1]
                    assert "查阅档案" in state["requests"][0] and "确认访问" in state["requests"][0]
                    step("hide")
                    wait_for(lambda: not visible(app.pid))
                    subprocess.run([EXE], env=env, cwd=home, check=True, timeout=10)
                    wait_for(lambda: visible(app.pid))
                    assert view()["requests"] == state["requests"]
                    capture(app.pid, "intervention-pending")
                    step("present")
                    wait_for(lambda: view()["address"].endswith("/entry"))
                    step("review")
                    wait_for(lambda: any("复核中" in row for row in view()["requests"]))
                    print("", file=work.stdin, flush=True)
                    milestone(work, "denied")
                    wait_for(lambda: "未通过" in view()["requests"][0])
                    wait_for(lambda: "/painted/entry" in server.paths)
                    step(f"article {entry}")
                    wait_for(lambda: any(p.startswith("/confirmed/") for p in server.paths))
                    assert server.paths.count("/entry") == 1
                    capture(app.pid, "intervention-entry")
                    print("", file=work.stdin, flush=True)
                    milestone(work, "resumed")
                    wait_for(lambda: len(view()["requests"]) == 1)
                    assert "占用" in view()["reason"]
                    step(f"article {entry}")
                    time.sleep(0.2)
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 1
                    capture(app.pid, "intervention-resumed")
                    step("hide")
                    wait_for(lambda: not visible(app.pid))
                    print("", file=work.stdin, flush=True)
                    wait_for(lambda: visible(app.pid))
                    wait_for(lambda: view()["address"].endswith("/popup"))
                    capture(app.pid, "intervention-popup")
                    wait_for(lambda: "/painted/popup" in server.paths)
                    step(f"article {popup}")
                    wait_for(lambda: "/manual" in server.paths)
                    [child] = milestone(work, "manual")
                    wait_for(lambda: view()["address"].endswith("/manual"))
                    wait_for(lambda: "/painted/manual" in server.paths)
                    step(f"article {child}")
                    wait_for(lambda: len([p for p in server.paths if p.startswith("/confirmed/")]) == 2)
                    capture(app.pid, "intervention-manual")
                    print("", file=work.stdin, flush=True)
                    milestone(work, "restored")
                    wait_for(lambda: not view()["requests"])
                    step(f"article {child}")
                    time.sleep(0.2)
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 2
                    assert server.paths.count("/popup") == server.paths.count("/manual") == 1
                    print(work.communicate("\n", timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {events.get(timeout=5) for _ in range(4)} == {
                f"closed {i}" for i in (entry, opener, popup, child)
            }
            args = [caller, "--ignored", "--exact", "intervention_races", "--nocapture"]
            with subprocess.Popen(
                args, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
            ) as work:
                try:
                    [target] = milestone(work, "replace")
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/reload"))
                    wait_for(lambda: server.paths.count("/painted/reload") == 1)
                    step(f"swap {target}")
                    milestone(work, "failed")
                    milestone(work, "navigate")
                    wait_for(lambda: view()["address"].endswith("/reload"))
                    wait_for(lambda: server.paths.count("/painted/reload") == 2)
                    capture(app.pid, "intervention-review")
                    step(f"article {target}")
                    milestone(work, "expired")
                    wait_for(lambda: not view()["requests"])
                    wait_for(lambda: "/painted/landing" in server.paths)
                    step(f"article {target}")
                    time.sleep(0.2)
                    assert server.paths.count("/reload") == 2 and server.paths.count("/landing") == 1
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 2
                    print("", file=work.stdin, flush=True)
                    milestone(work, "reviewing")
                    wait_for(lambda: any("复核中" in row for row in view()["requests"]))
                    step("cancel_request")
                    print(work.communicate(timeout=6)[0])
                    assert work.returncode == 0
                    assert events.get(timeout=5) == f"closed {target}"
                    assert not view()["requests"]
                finally:
                    if work.poll() is None:
                        work.kill()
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
    with (
        tempfile.TemporaryDirectory(prefix="assist-", dir="/tmp") as home,
        ThreadingHTTPServer(("127.0.0.1", 0), Article) as http,
    ):
        http.paths = []
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, caller)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
