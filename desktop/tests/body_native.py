"""An original form in the literature profile, a real CEF host and an isolated Library."""
import json
import os
import signal
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from browser import CALLER, EVIDENCE, TEMP_ROOT, desktop, access_cli, wait_for

# Structural form and redirect from Allfold body-native.fixture.cjs, R059.
FORM = b"""<article><div class="download-pdf"><form class="ft-download-content__form--pdf"
   action="/deliver/fulltext/micro/issue/body.pdf" target="body" method="post">
   <input type="hidden" name="once" value="active + only">
   <input name="omit" disabled><button type="submit" name="format" value="pdf">Download PDF</button>
   </form></div><iframe name="body"></iframe></article>"""
POST = "/deliver/fulltext/micro/issue/body.pdf"
PDF = "/docserver/fulltext/micro/issue/body.pdf"


class Publisher(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(("GET", self.path))
        if self.path == "/article":
            self.server.navigation = time.monotonic()
            self.send_response(302)
            self.send_header("Retry-After", "1")
            self.send_header("Location", "/edition")
            self.end_headers()
            return
        if self.path == "/edition":
            self.server.nav_times.append(time.monotonic() - self.server.navigation)
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Set-Cookie", "article=active; Path=/; HttpOnly")
            # Same successful controls in the wide and narrow layouts.
            form = FORM.split(b"<iframe")[0] + b"</article>"
            data = form + FORM + form.replace(b'target="body"', b'target="_blank"')
            other = form.replace(b'target="body"', b'target="other"')
            data += other + other.replace(b'active + only', b'different revision')
            data += b"""<iframe name="other"></iframe>
                <form action="/collision?wide" target="body"><button class="collision" name="id" value="1">PDF</button></form>
                <form action="/collision?narrow" target="body"><button class="collision" name="id" value="1">PDF</button></form>
                <a id="limited" href="/limited" target="body">PDF</a>
                <a id="inline" href="/inline" target="new-body"
                 onclick="let f=document.createElement('iframe');f.name='new-body';document.querySelector('body').appendChild(f);f.src=this.href;return false">PDF</a><a id="duplicate" href="/duplicate" target="body"
                 onclick="setTimeout(() => frames.other.location='/duplicate', 0)">PDF</a>"""
        elif self.path in ("/rate", "/limited", "/after"):
            self.server.received[self.path] = time.monotonic()
            self.send_response({"/rate": 429, "/limited": 503, "/after": 404}[self.path])
            self.send_header("Content-Type", "text/html")
            self.send_header("Retry-After", "1")
            data = b"<title>Try again later</title>"
        elif self.path == "/long":
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            data = b'<form method="post" action="/slow"><button id="download">PDF</button></form>'
        elif self.path == "/collision?id=1":
            # Inject another file after the request reached the server, before
            # Chromium has received permission to save the item.
            documents = home / "Library/Application Support/AI4ld/Documents"
            stage, = [d for d in documents.glob("*/.*") if d.is_dir()]
            self.server.foreign = stage / "output"
            with self.server.foreign.open("xb") as other:
                other.write(b"%PDF-other")
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            self.send_header("Content-Disposition", "attachment; filename=body.pdf")
            data = b"%PDF-paper"
        elif self.path == "/inline":
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            data = b"%PDF-inline"
        elif self.path == "/duplicate":
            if self.server.requests.count(("GET", self.path)) == 2:
                time.sleep(2)
            self.send_response(200)
            self.send_header("Content-Type", "application/pdf")
            self.send_header("Content-Disposition", "attachment; filename=duplicate.pdf")
            data = b"%PDF-duplicate"
        elif self.path == PDF:
            self.server.post_times.append(time.monotonic() - self.server.post)
            self.send_response(200)
            if self.server.requests.count(("GET", PDF)) == 1:
                self.send_header("Content-Type", "application/pdf")
                self.send_header("Content-Disposition", "attachment; filename=article.pdf")
                data = b"%PDF-original"
            else:
                self.send_header("Content-Type", "application/json")
                data = b'{"next":"article"}'
        else:
            self.send_error(404)
            return
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        self.server.requests.append(("POST", self.path))
        body = self.rfile.read(int(self.headers["Content-Length"]))
        if self.path == "/slow":
            self.send_response(206 if self.server.case == "partial" else 200)
            if self.server.case == "partial":
                self.send_header("Content-Range", "bytes 0-262148/500000")
            if self.server.case == "short":
                self.send_header("Content-Length", "500000")
            self.send_header("Content-Type", "application/pdf")
            self.send_header("Content-Disposition", "attachment; filename=slow.pdf")
            self.end_headers()
            self.wfile.write(b"%PDF-" + b"x" * 262144)
            self.wfile.flush()
            if self.server.case in ("late", "partial", "short"):
                assert self.server.release.wait(10)
                self.server.closed.set()
                return
            self.connection.settimeout(15)
            if not self.connection.recv(1):
                self.server.closed.set()
            return
        assert body == b"once=active+%2B+only&format=pdf"
        assert self.headers["Cookie"] == "article=active"
        self.server.post = time.monotonic()
        self.send_response(303)
        self.send_header("Retry-After", "1")
        self.send_header("Location", PDF)
        self.end_headers()


def stop(home, env, ui, case, cli):
    count = server.requests.count(("POST", "/slow"))
    server.case = case
    server.release = threading.Event()
    server.closed.clear()
    if case == "late":
        (home / "hold-native").touch()
    with subprocess.Popen([CALLER, "--ignored", "--exact", "body_native::in_progress", "--nocapture"],
                          cwd=home, env={**env, "NATIVE_STOP": case}, stdout=subprocess.PIPE, text=True) as sample:
        _, task, pid = next(line.split() for line in sample.stdout if line.startswith("in_progress "))
        print(case, task)
        if case in ("late", "partial", "short"):
            server.release.set()
            if case == "late":
                wait_for(lambda: (home / "native-completed").exists())
                assert cli("material", "cancel", task)["accepted"]
        elif case == "cancel":
            assert cli("material", "cancel", task)["accepted"]
        elif case == "lost":
            os.kill(int(pid), signal.SIGKILL)
        elif case == "crash":
            ui.app.kill()
            ui.app.wait(timeout=5)
        else:
            ui.step(case)
            wait_for(lambda: "1 项正文下载" in ui.view()["prompt"])
            ui.step("confirm")
        assert server.closed.wait(7)
        assert sample.wait(timeout=10) == 0
        print(sample.stdout.read())
        status = cli("material", "status", task)
        print(case, status["state"], status["bytes"], status["warnings"])
        assert status["bytes"] == 262149
        if case == "late":
            (home / "hold-native").unlink()
            assert status["cancel_requested"] and status["state"] == "succeeded"
            assert Path(status["material"]["path"]).read_bytes() == b"%PDF-" + b"x" * 262144
        else:
            assert not status["material"]
        assert server.requests.count(("POST", "/slow")) == count + 1
        assert not any(method == "GET" and path == "/slow" for method, path in server.requests)
        if case not in ("crash", "lost"):
            assert not status["warnings"]


with ThreadingHTTPServer(("127.0.0.1", 0), Publisher) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    home = Path(folder)
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}")
    server.requests = []
    server.received = {}
    server.nav_times = []
    server.post_times = []
    server.closed = threading.Event()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        binary = access_cli(home, env)[0][0]

        def cli(*args):
            return json.loads(subprocess.check_output([binary, *args], cwd=home, env=env, timeout=20))

        env["AI4LD_TEST_CLI"] = binary
        env["AI4LD_TEST_DROP_NATIVE_RECEIPT"] = "1"
        with desktop(home, env) as ui:
            sample = subprocess.run(
                [CALLER, "--ignored", "--exact", "body_native::original_action", "--nocapture"],
                cwd=home, env=env, check=True, timeout=30, text=True, stdout=subprocess.PIPE)

            print(sample.stdout)
            assert server.foreign.read_bytes() == b"%PDF-other"
            assert "dropped native receipt" in list(ui.events.queue)
            task = next(line.split()[1] for line in sample.stdout.splitlines() if line.startswith("associated "))
            status = cli("material", "status", task)
            item, = cli("material", "list", status["paper_id"])["items"]
            assert item["version"] == "published" and item["is_pdf"]
            assert item["material_id"] == status["material_id"]
            assert Path(item["path"]).read_bytes() == b"%PDF-original"
            print("redirect delays", server.nav_times, server.post_times)
            assert min(server.nav_times + server.post_times) >= 1
            received = server.received
            print("GET → native → GET", received)
            assert received["/limited"] - received["/rate"] >= 1
            assert received["/after"] - received["/limited"] >= 1
            assert [r for r in server.requests if r[1] != "/favicon.ico"] == [
                ("GET", "/article"), ("GET", "/edition"), ("POST", POST), ("GET", PDF), ("POST", POST), ("GET", PDF),
                ("GET", "/rate"), ("GET", "/limited"), ("GET", "/after"),
                ("GET", "/duplicate"), ("GET", "/duplicate"), ("GET", "/article"), ("GET", "/edition"), ("GET", "/collision?id=1"), ("GET", "/inline")]
            for case in ("cancel", "partial", "short", "late", "clear", "lost", "quit"):
                stop(home, env, ui, case, cli)
            assert ui.app.wait(timeout=10) == 0
        with desktop(home, env) as ui:
            stop(home, env, ui, "crash", cli)
    finally:
        server.shutdown()
print("PASS", EVIDENCE)
