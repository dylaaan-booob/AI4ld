"""Actual profile GET through the execution service, inspected by the CLI."""
from browser import CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for
from session import offline_cli
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
import threading
import time

PDF = (DESKTOP.parent / "crates/ai4ld-cli/tests/material/manuscript.pdf").read_bytes() + b"\0\xff" * 500000


class Origin(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append((self.command, self.path))
        self.server.received[self.path] = self.headers
        if self.path in ("/cancel", "/clear", "/quit"):
            self.send_response(200)
            self.send_header("Content-Length", str(len(PDF)))
            self.end_headers()
            self.wfile.write(PDF[:100000])
            self.connection.settimeout(15)
            if self.connection.recv(1) == b"":
                self.server.closed.add(self.path)
            return
        if self.path in ("/redirect", "/same", "/cross"):
            self.send_response(302)
            self.send_header("Location", {
                "/redirect": "/same",
                "/same": f"http://localhost:{self.server.server_port}/cross",
                "/cross": f"http://127.0.0.1:{self.server.server_port}/body",
            }[self.path])
            if self.path == "/redirect":
                self.send_header("Set-Cookie", "sample=first; Path=/; SameSite=Lax")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream")
        self.end_headers()
        self.wfile.write(PDF[:2])
        self.wfile.flush()
        time.sleep(.15)
        self.wfile.write(PDF[2:])

    do_HEAD = do_GET


def exercise(home, server):
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               GET_ORIGIN=f"http://127.0.0.1:{server.server_port}")
    env["AI4LD_TEST_URL"] = env["GET_ORIGIN"] + "/unused"
    _, query = offline_cli(home, env)
    with desktop(home, env) as ui:
        assert not ui.view()["tabs"]
        def submit(path):
            service = subprocess.Popen([DESKTOP.parent / "target/debug/ai4ld", "--execution-runtime"],
                                       cwd=home, env=env, stdout=subprocess.PIPE)
            assert service.stdout.read(1)
            output = subprocess.check_output([CALLER, "--ignored", "--exact", "body::profile_get", "--nocapture"],
                                             cwd=home, env={**env, "GET_PATH": path}, text=True, timeout=25)
            _, task, paper = next(line for line in output.splitlines() if line.startswith("submitted ")).split()
            return service, task, paper

        service, task, paper = submit("redirect")
        with service:
            result = query("material", "wait", task)
            print(result)
            assert result["state"] == "succeeded" and result["writer_closed"]
            assert result["transfer"] == "completed" and result["bytes"] == len(PDF)
            assert service.wait(timeout=5) == 0
        item, = query("material", "list", paper)["items"]
        assert query("material", "status", task) == result
        assert result["material"] == item and item["version"] == "accepted manuscript"
        assert Path(item["path"]).read_bytes() == PDF
        assert not ui.view()["tabs"]
        assert server.requests == [("GET", path) for path in ("/redirect", "/same", "/cross", "/body")], server.requests
        headers = server.received
        for path, fields in headers.items():
            print(path, fields.get("Referer"), fields.get("Accept"), fields.get("X-Article"), fields.get("Cookie"))
            assert fields["Accept"] == "application/pdf"
        origin = env["GET_ORIGIN"]
        assert headers["/same"]["Cookie"] == "sample=first"
        assert not headers["/cross"].get("Cookie")
        for path in ("/redirect", "/same"):
            assert headers[path]["X-Article"] == "sample"
            assert headers[path]["Referer"] == origin + "/articles/123"
        for path in ("/cross", "/body"):
            assert not headers[path].get("X-Article")
            assert headers[path]["Referer"] == origin + "/"
        for action in ("cancel", "clear", "quit"):
            service, task, paper = submit(action)
            with service:
                wait_for(lambda: query("material", "status", task)["bytes"] == 100000)
                active = query("material", "status", task)
                print(action, active)
                assert active["total"] == len(PDF) and not active["writer_closed"]
                if action == "cancel":
                    assert query("material", "cancel", task)["accepted"]
                else:
                    ui.step(action)
                    wait_for(lambda: "1 项正文下载" in ui.view()["prompt"])
                    ui.step("confirm")
                wait_for(lambda: "/" + action in server.closed)
                result = query("material", "wait", task)
                print(action, result)
                assert service.wait(timeout=5) == 0
                assert result["state"] == "cancelled" and result["writer_closed"]
                assert not query("material", "list", paper)["items"]
                assert server.requests.count(("GET", "/" + action)) == 1
        assert ui.app.wait(timeout=10) == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
        home = Path(root) / "home"
        home.mkdir()
        with ThreadingHTTPServer(("127.0.0.1", 0), Origin) as server:
            server.requests, server.received, server.closed = [], {}, set()
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                exercise(home, server)
            finally:
                server.shutdown()
    print("PASS", EVIDENCE)
