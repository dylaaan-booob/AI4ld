"""Publication-specific recovery through the real execution service and CEF."""
from contextlib import contextmanager
from http.server import ThreadingHTTPServer
from pathlib import Path
import json
import select
import subprocess
import tempfile
import threading

from browser import (BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, access_cli, desktop,
                     paint_signal, wait_for, wait_for_button)
from session import offline_cli
import portal

PDF = b"%PDF-journal"
LOGIN = b"<style>" + b" " * 70000 + b"</style>" + b'<main><h1>Sign in</h1><p>Sign in to view this article</p><form><input type="password"></form></main>'


class Site(portal.Site):
    def do_POST(self):
        assert self.path == "/form"
        self.server.paths.append("POST")
        assert self.rfile.read(int(self.headers["Content-Length"])) == b"once=selected"
        self.send_response(200)
        if self.server.mode == "denied":
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(LOGIN)
            return
        self.send_header("Content-Type", "application/pdf")
        self.send_header("Content-Disposition", "attachment")
        self.end_headers()
        self.wfile.write(PDF)

    def do_HEAD(self):
        self.server.paths.append("HEAD")
        self.send_error(405)

    def do_GET(self):
        mode = self.server.mode
        if mode == "xhr" and self.path not in ("/article", "/pdf"):
            return super().do_GET()
        self.server.paths.append(self.path)
        self.send_response(403 if mode in ("forbidden", "expired") and self.path == "/pdf" else 200)
        self.send_header("Cache-Control", "no-store")
        body = b"<main>Journal</main>"
        if self.path == "/article":
            body = b"""<title>Article</title><main>Article
                <form action="/form" method="POST"><button id="pdf" name="once" value="selected">PDF</button></form>
                </main>"""
            if mode == "processing":
                body += b"""<script>document.title = 'Just a moment...';
                    setTimeout(async () => { await fetch('/usable'); document.title = 'Article' }, 900)
                    </script>"""
            elif mode in ("verify", "cancel", "stale"):
                body += b"""<div class="h-captcha" id="check">Verify you are human</div>
                    <script>fetch('/approved').then(() => check.remove())</script>"""
            elif self.server.mode != "denied":
                body += b"""<dialog open aria-modal="true"><form><input type=password></form></dialog>"""
                if mode == "unlock":
                    body += b"""<script>onstorage = () => document.querySelector('dialog').remove()</script>"""
            if not BACKGROUND:
                body = body.split(b"<script>")[0] + b"""
                    <button style="position:fixed;left:0;top:0;width:180px;height:72px"
                        onclick="window.open('/confirm')">Verify access</button>
                    <style>body{padding-top:80px}</style>""" + paint_signal(button=True)
        if self.path == "/confirm":
            body = b"""<title>Access check</title><main>Waiting for confirmation</main>
                <script>fetch('/approved').then(() => {
                    opener.document.getElementById("check").remove(); window.close()
                })</script>""" + paint_signal()
        if self.path == "/approved":
            self.server.release.wait(12)
        if self.path == "/entry":
            if mode in ("challenge", "shared"):
                body = b'<title>Verify you are human</title><main><h1>Verify you are human</h1></main>'
            else:
                self.send_header("Set-Cookie", "journal=open; Path=/")
                if mode == "unlock":
                    body += b"<script>localStorage.setItem('journal','open')</script>"
        if self.path == "/pdf":
            body = {
                "forbidden": b"<title>Forbidden</title>",
                "expired": b'{"error":"expired signature"}',
                "persistent": b'{"detail":"' + b"x" * 70000 + b'","status":401,"error":"Authentication required"}',
                "optional": LOGIN + b"<main><h1>Journal</h1><p>Article text</p></main>"
                            b"<form><input type=password></form>",
                "open": PDF if "journal=open" in self.headers.get("Cookie", "") else LOGIN,
            }.get(mode, LOGIN)
        self.send_header("Content-Type", "application/pdf" if body == PDF else "text/html")
        self.end_headers()
        self.wfile.write(body)


def visit(home, site):
    port = site.server_port
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="cen.acs.org", AI4LD_TEST_URL=f"http://127.0.0.1:{port}", AI4LD_TEST_CLI=DESKTOP.parent / "target/debug/ai4ld")
    _, access = access_cli(home, env)
    _, cli = offline_cli(home, env)
    access("institution", portal.SCHOOL)
    service, = access("add", "--direct", f"http://entry.test:{port}/entry")["services"]

    @contextmanager
    def acquire(mode, native=False):
        site.mode = mode
        site.paths.clear()
        caller_env = dict(env)
        if native:
            caller_env["NATIVE_FORM"] = "1"
        with subprocess.Popen([CALLER, "--ignored", "--exact", "body_native::body_access", "--nocapture"],
                              cwd=home, env=caller_env, stdout=subprocess.PIPE, text=True) as caller:
            _, task, paper = next(line for line in caller.stdout if line.startswith("submitted ")).split()
            try:
                yield task
            finally:
                if not cli("material", "status", task)["settled"]:
                    cli("material", "cancel", task)
                    site.mode = "open"
            result = cli("material", "wait", task)
            print(mode, site.paths, result["state"], result["transfer"], result["bytes"], result["error"])
            assert caller.wait(timeout=10) == 0 and "HEAD" not in site.paths
            assert cli("material", "status", task) == result
            items = cli("material", "list", paper)["items"]
            if result["state"] == "succeeded":
                item, = items
                assert result["writer_closed"] and item == result["material"]
                assert Path(item["path"]).read_bytes() == PDF
                cli("material", "remove", paper, item["material_id"], item["original_id"])
            else:
                assert not items and result["material"] is None

    with desktop(home, {**env, "AI4LD_TEST_URL": env["AI4LD_TEST_URL"] + "/wayfless"}) as ui:
        if not BACKGROUND:
            with acquire("verify", native=True) as task:
                def current():
                    return cli("material", "status", task).get("intervention", {})
                try:
                    wait_for(current)
                    pending = current()
                    page = pending["page"]["id"]
                    cli("material", "present", task, pending["id"], pending["revision"])
                    wait_for_button(ui, site, page, "/article")
                    wait_for(lambda: current().get("presented"))
                    pending = current()
                    cli("material", "review", task, pending["id"], pending["revision"])
                    wait_for(lambda: current().get("feedback"))
                    ui.screenshot("body-intervention")
                    ui.step(f"article {page}")
                    wait_for(lambda: "/painted/confirm" in site.paths and "/approved" in site.paths)
                    ui.screenshot("body-popup")
                    assert "POST" not in site.paths
                finally:
                    site.release.set()
                assert cli("material", "wait", task)["state"] == "succeeded"
                assert site.paths.count("POST") == 1 and site.paths.count("/article") == 1
            return

        with acquire("processing", native=True) as task:
            result = cli("material", "wait", task)
            assert result["state"] == "succeeded", result
            assert [p for p in site.paths if p != "/favicon.ico"] == ["/article", "/usable", "POST"], site.paths
        with acquire("no-default", native=True) as task:
            result = cli("material", "wait", task)
            assert result["state"] == "failed" and result["transfer"] == "not_started", result
            assert "POST" not in site.paths and "/entry" not in site.paths
            assert "没有默认" in result["error"]["message"]
        access("map", service["id"], "--issn", "0028-0836")
        for mode in ("optional", "forbidden", "expired"):
            with acquire(mode) as task:
                result = cli("material", "wait", task)
                assert result["state"] == "failed" and result["error"]["kind"] == "invalid_body"
                assert site.paths.count("/pdf") == 1 and "/entry" not in site.paths
        with acquire("denied", native=True) as task:
            result = cli("material", "wait", task)
            assert result["state"] == "failed" and result["transfer"] == "completed", result
            assert site.paths.count("POST") == 1 and "/entry" not in site.paths
            assert result["error"]["kind"] == "access_conflict"
        with acquire("verify", native=True) as task:
            try:
                wait_for(lambda: "/approved" in site.paths)
                wait_for(lambda: cli("material", "status", task).get("intervention")
                         or cli("material", "status", task)["settled"])
                status = cli("material", "status", task)
                print(site.paths, status)
                assert "POST" not in site.paths and status["transfer"] == "not_started"
                pending = status["intervention"]
                assert not pending["presented"]
            finally:
                site.release.set()
            assert cli("material", "wait", task)["state"] == "succeeded"
            assert site.paths.count("POST") == 1 and "/entry" not in site.paths
            for operation in ("present", "review"):
                stale = subprocess.run([env["AI4LD_TEST_CLI"], "material", operation, task,
                                        pending["id"], pending["revision"]], env=env, cwd=home,
                                       text=True, capture_output=True, timeout=5)
                assert stale.returncode == 1 and json.loads(stale.stderr)["code"] == "access_conflict", stale
        for mode in ("cancel", "stale"):
            site.release.clear()
            with acquire(mode, native=True) as task:
                try:
                    wait_for(lambda: cli("material", "status", task).get("intervention"))
                    if mode == "cancel":
                        assert cli("material", "cancel", task)["accepted"]
                    else:
                        page = cli("material", "status", task)["intervention"]["page"]["id"]
                        ui.step(f"swap {page}")
                        wait_for(lambda: site.paths.count("/article") == 2)
                    result = cli("material", "wait", task)
                    assert result["state"] == ("cancelled" if mode == "cancel" else "failed")
                    assert not result.get("intervention") and "POST" not in site.paths
                finally:
                    site.release.set()
            assert "POST" not in site.paths

        with acquire("shared") as task:
            wait_for(lambda: cli("material", "status", task).get("intervention"))
            other = access("prepare", service["id"], "--background")["latest"]["id"]
            assert cli("material", "cancel", task)["accepted"]
            cancelled = cli("material", "wait", task)
            assert cancelled["state"] == "cancelled" and not cancelled.get("intervention")
            shared = access("progress", other)["latest"]
            assert not shared["settled"] and site.paths.count("/entry") == 1
            site.mode = "open"
            ui.step(f"swap {shared['interventions'][0]['page']['id']}")
            assert access("wait", other)["latest"]["outcome"] == "Opened"
            assert site.paths.count("/pdf") == 1

        with acquire("challenge") as task:
            wait_for(lambda: "/entry" in site.paths)
            with subprocess.Popen([env["AI4LD_TEST_CLI"], "material", "wait", task], cwd=home, env=env,
                                  stderr=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as waiter:
                try:
                    assert select.select([waiter.stderr], [], [], 5)[0]
                    notice = json.loads(waiter.stderr.readline())
                    assert notice["code"] == "intervention_required" and notice["acquisition_id"] == task
                    current = cli("material", "status", task)
                    pending = current["intervention"]
                    assert pending["id"] == notice["request_id"] and not pending["presented"]
                    assert current["writer_closed"] and current["transfer"] == "completed"
                    site.mode = "open"
                    ui.step(f"swap {pending['page']['id']}")
                    assert waiter.wait(timeout=10) == 0
                    result = json.loads(waiter.stdout.read())
                    assert result["state"] == "succeeded" and not result.get("intervention")
                finally:
                    if waiter.poll() is None:
                        waiter.kill()
            assert [p for p in site.paths if p in ("/entry", "/pdf")] == ["/pdf", "/entry", "/entry", "/pdf"]
        with acquire("open") as task:
            assert cli("material", "wait", task)["state"] == "succeeded"
            assert site.paths.count("/pdf") == 1 and "/entry" not in site.paths
        with acquire("persistent", native=True) as task:
            result = cli("material", "wait", task)
            assert result["state"] == "failed" and result["transfer"] == "not_started"
            assert "POST" not in site.paths and site.paths.count("/entry") == 1
        with acquire("persistent") as task:
            result = cli("material", "wait", task)
            assert result["state"] == "failed" and "仍要求认证" in result["error"]["message"]
            assert site.paths.count("/entry") == 1 and site.paths.count("/pdf") == 2
        with acquire("unlock", native=True) as task:
            result = cli("material", "wait", task)
            assert result["state"] == "succeeded", result
            assert [p for p in site.paths if p != "/favicon.ico"] == ["/article", "/entry", "POST"]

        other = access("add", "--direct", f"http://entry.test:{port}/second")["services"][-1]["id"]
        access("map", other, "--issn", "0036-8075")
        with acquire("conflict") as task:
            result = cli("material", "wait", task)
            assert result["state"] == "failed" and "多个访问服务" in result["error"]["message"]
            assert "/entry" not in site.paths and "/second" not in site.paths
        for mapping in access("show")["mappings"]:
            access("unmap", mapping["revision"])
        product = access("add", "--carsi", portal.PRODUCT)["services"][-1]["id"]
        access("map", product, "--issn", "0028-0836")
        for native in (False, True):
            with acquire("xhr", native) as task:
                result = cli("material", "wait", task)
                assert result["state"] == "failed" and "会话已失效" in result["error"]["message"]
                assert site.paths.count(portal.PRESELECT) == 1 and portal.LOGIN + "?expired" in site.paths
                assert site.paths.count("/pdf") == (0 if native else 1) and "POST" not in site.paths


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
        home = Path(root) / "home"
        home.mkdir()
        with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site:
            site.paths = []
            site.release = threading.Event()
            threading.Thread(target=site.serve_forever, daemon=True).start()
            try:
                visit(home, site)
            finally:
                site.shutdown()
    print("PASS", EVIDENCE)
