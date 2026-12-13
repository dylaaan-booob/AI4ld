"""Isolated native GET acceptance against a desktop-test bundle."""
from browser import TEMP_ROOT, MODE, Desktop, APP, DESKTOP, EVIDENCE, EXE, alive, paint_signal
from host import compile_caller, visible, wait_for
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import tempfile
import threading
import time
import uuid


class Origin(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(self.path)
        if self.path in ("/page", "/verify"):
            self.server.cookies[self.path] = self.headers.get("Cookie")
        if self.path == "/asset":
            self.send_response(200)
            self.send_header("Cache-Control", "public, max-age=3600")
            self.send_header("Content-Length", "3")
            self.end_headers()
            self.wfile.write(b"abc")
            return
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/destination")
            self.end_headers()
            return
        # Neither a completed nor a cancelled 302 without Location is a redirect.
        self.send_response({"/busy": 503, "/missing": 302, "/cancel": 302}.get(self.path, 200))
        if self.path == "/seed":
            self.send_header("Set-Cookie", "native=one; Path=/")
        if self.path == "/page":
            self.send_header("Set-Cookie", "page=two; Path=/")
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<!doctype html><title>Ocean data</title>
            <style>body { margin: 12%; font: 18px system-ui; color: #13565a }</style>
            <h1>Ocean data</h1><p>Research notes</p>
            <script>fetch('/asset').then(r=>r.text()).then(t=>fetch('/loaded/'+t))</script>""")
            self.wfile.write(paint_signal())
            return
        if self.path == "/crash":
            self.connection.settimeout(10)
            self.connection.recv(1)
            return
        if self.path == "/cancel":
            self.send_header("Content-Length", "5")
            self.end_headers()
            self.wfile.write(b"wait")
            time.sleep(0.2)
            self.server.cancel.set()
            self.connection.settimeout(10)
            if self.connection.recv(1) == b"":
                self.server.closed.set()
            return
        if self.path == "/slow":
            time.sleep(5.3)
        if self.path == "/full":
            self.send_header("Content-Length", str(512 * 1024))
            self.end_headers()
            self.wfile.write(b"\xff" * (512 * 1024))
            return
        if self.path == "/partial":
            self.send_header("Content-Length", "7")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(bytes([0, 1, 255]))
        if self.path == "/large":
            self.wfile.write(b"x")


def lose_receipt(home, server, pid, instance, url):
    # Forward a complete native GET into the real host and close without
    # reading its receipt. Lookup uses the original instance and operation.
    def request(operation, command, discard=False):
        with socket.socket(socket.AF_UNIX) as stream:
            stream.settimeout(5)
            stream.connect(str(home / ".ai4ld/browser.sock"))
            with stream.makefile("rb") as reader:
                def frame():
                    return json.loads(reader.read(int.from_bytes(reader.read(4), "big")))
                version = reader.read(1)
                stream.sendall(version)
                host = frame()
                assert host["pid"] == pid and host["id"] == instance
                data = json.dumps([instance, operation, command]).encode()
                stream.sendall(len(data).to_bytes(4, "big") + data)
                if not discard:
                    return frame()["Ok"]["Get"]

    get_id, start = str(uuid.uuid4()), str(uuid.uuid4())
    request(start, {"Execute": {"Get": {"Start": {"id": get_id, "url": url, "limit": 3}}}}, True)
    wait_for(lambda: "/lost" in server.requests)
    assert request(start, "Lookup") == "Started"

    def completed():
        op = str(uuid.uuid4())
        result = request(op, {"Execute": {"Get": {"Poll": get_id}}})
        if result == "Pending":
            return False
        assert result["Complete"]["Response"]["body"] == [0, 1, 255]
        return True

    wait_for(completed)
    assert server.requests.count("/lost") == 1
    print("recovered", start, "requests", server.requests.count("/lost"))


def check_host(home, pid, stage, running, shown):
    live = alive(pid)
    print(stage, pid, "alive", live, "socket", (home / ".ai4ld/browser.sock").is_socket(), flush=True)
    try:
        observed = visible(pid)
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        print(stage, pid, "visible failed", error, flush=True)
        raise
    print(stage, pid, "visible", observed, flush=True)
    assert live == running, (stage, pid, "alive", live)
    assert observed == shown, (stage, pid, "visible", observed)


def exercise(home, server, caller):
    (home / "Applications").mkdir()
    (home / "Applications/AI4ld.app").symlink_to(APP)
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    origin = f"http://127.0.0.1:{server.server_port}"
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home,
               TMPDIR=home, GET_ORIGIN=origin)
    command = [caller, "--ignored", "--exact", "native_get", "--nocapture"]
    if MODE != "foreground":
        background_get(home, server, command, env, origin)
    if MODE != "background":
        shared_profile(home, server, command, {**env, "GET_PROFILE": "1", "AI4LD_TEST_URL": origin + "/page"})


def background_get(home, server, command, env, origin):
    with subprocess.Popen(command, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as task:
        pid = None
        try:
            line = next(s for s in task.stdout if s.startswith("host "))
            print(line.strip())
            pid = int(line.split()[1])
            assert server.cancel.wait(20)
            print("cancel", file=task.stdin, flush=True)
            assert server.closed.wait(2)
            print("requests", server.requests)
            check_host(home, pid, "cancel completed", running=True, shown=False)
            assert server.requests == [
                "/first", "/redirect", "/busy", "/missing", "/large",
                "/partial", "/full", "/slow", "/cancel",
            ]
            lose_receipt(home, server, pid, line.split()[2], origin + "/lost")
            print("crash test", file=task.stdin, flush=True)
            for line in task.stdout:
                print(line.strip())
                if line.startswith("pending"):
                    break
            wait_for(lambda: "/crash" in server.requests)
            os.kill(pid, signal.SIGKILL)
            wait_for(lambda: not alive(pid))
            check_host(home, pid, "after deliberate kill", running=False, shown=False)
            assert task.wait(timeout=10) == 0
            print(task.stdout.read())
            assert server.requests.count("/crash") == 1
        finally:
            if task.poll() is None:
                task.kill()
            if pid and alive(pid):
                os.kill(pid, signal.SIGKILL)
                wait_for(lambda: not alive(pid))


def shared_profile(home, server, command, env):
    with subprocess.Popen([EXE], cwd=home, env=env, text=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as app:
        try:
            ui = Desktop(app)
            step, view = ui.step, ui.view
            with subprocess.Popen(command, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as task:
                try:
                    assert next(s for s in task.stdout if s.startswith("host ")).split()[1] == str(app.pid)
                    assert next(s for s in task.stdout if s.startswith("seeded"))
                    assert view()["tabs"] == []
                    step("open")
                    opened = ui.event(5)
                    assert opened.startswith("isolated contexts ")
                    wait_for(lambda: "/loaded/abc" in server.requests)
                    wait_for(lambda: view()["tabs"] == ["Ocean data"])
                    print("ready", file=task.stdin, flush=True)
                    assert task.wait(timeout=10) == 0
                    current = view()
                    assert current["tabs"] == ["Ocean data"] and current["selected"] == "Ocean data"
                    check_host(home, app.pid, "visible control", running=True, shown=True)
                    wait_for(lambda: "/painted/page" in server.requests)
                    ui.screenshot("native-get")
                    print("cookies", server.cookies, "asset requests", server.requests.count("/asset"))
                    assert server.cookies["/page"] == "native=one"
                    assert set(server.cookies["/verify"].split("; ")) == {"native=one", "page=two"}
                    assert server.requests.count("/asset") == 1
                    step("exit")
                    assert app.wait(timeout=10) == 0
                    assert ui.event(3) == f"closed {opened.split()[-1]}"
                finally:
                    if task.poll() is None:
                        task.kill()
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    subprocess.run(["swiftc", DESKTOP / "tests/window.swift", "-o", EVIDENCE / "window"], check=True)
    with tempfile.TemporaryDirectory(prefix="ai4ld-get-", dir=TEMP_ROOT) as root:
        home = Path(root) / "home"
        home.mkdir()
        with ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
            server.requests, server.cookies = [], {}
            server.cancel, server.closed = threading.Event(), threading.Event()
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                exercise(home, server, caller)
            finally:
                server.shutdown()
    print("PASS", EVIDENCE)
