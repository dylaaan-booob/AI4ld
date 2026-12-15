"""Official material commands and article discovery in the isolated browser."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading
import time

from browser import CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, access_cli, wait_for
from session import offline_cli

ARTICLE = """<title>Article</title><meta name="citation_doi" content="10.1234/recovery">
<meta name="fulltext_pdf_url" content="/full">
<meta property="citation_pdf_url" content="/first">
<meta name="citation_pdf_url" content="/second">
<article>Journal article</article>"""


class Journal(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.forms.append((self.command, self.path, data, self.headers.get("Referer")))
        if self.path in ("/denied", "/challenge"):
            self.send_response(200)
            if self.path == "/challenge":
                self.send_header("cf-mitigated", "challenge")
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b'<title>Sign in</title><form><input type=password></form>')
            return
        self.serve_file()

    def serve_file(self):
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "application/pdf")
        self.send_header("Content-Disposition", "attachment; filename=body.pdf")
        self.end_headers()
        self.wfile.write(b"%PDF-native")

    def do_GET(self):
        if self.path.startswith("/submit"):
            self.server.forms.append((self.command, self.path, None, self.headers.get("Referer")))
            self.serve_file()
            return
        if not self.path.endswith("/favicon.ico"):
            self.server.paths.append(self.path)
        if self.server.gate == "rotate":
            if self.path == "/first":
                n = self.server.paths.count("/first")
                if n > 2:  # End an erroneous retry loop in the fixture.
                    self.send_error(403)
                    return
                self.send_response(302)
                self.send_header("Location", f"/verify?token={n}")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                return
            if self.path.startswith("/verify?"):
                document = self.headers.get("Sec-Fetch-Dest") == "document"
                self.send_response(200 if document else 403)
                self.send_header("Content-Type", "text/html")
                if not document:
                    self.send_header("cf-mitigated", "challenge")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(b"<main>Access checked</main>" if document else b"<main>Verification</main>")
                return
        if self.server.gate == "conflict":
            if self.path == "/first" and self.server.paths.count("/first") == 1:
                self.server.restricted = time.monotonic()
                self.send_response(503)
                self.send_header("Retry-After", "1")
                self.send_header("cf-mitigated", "challenge")
                self.end_headers()
                return
            if self.path == "/second":
                self.server.delay = time.monotonic() - self.server.restricted
            if self.path == "/first" and self.server.paths.count("/first") == 3:
                self.send_response(302)
                self.send_header("Location", "/doi/pdf/10.1234/other")
                self.end_headers()
                return
            if self.path == "/doi/pdf/10.1234/other":
                self.serve_file()
                return
        if self.path == "/second" and self.server.gate and self.server.valid != "/second":
            self.send_error(403)
            return
        if self.path == "/first" and self.server.gate:
            document = self.headers.get("Sec-Fetch-Dest") == "document"
            gate = self.server.gate
            if gate == "attachment" and self.server.paths.count("/first") >= 2:
                self.serve_file()
                return
            if gate in ("loop", "advance", "approved", "conflict") and document:
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Cache-Control", "no-store")
                if gate == "approved":
                    self.send_header("Set-Cookie", "access=temporary; Path=/first")
                if gate == "advance":
                    step = "granted" if "stage=first" in self.headers.get("Cookie", "") else "first"
                    self.send_header("Set-Cookie", f"stage={step}; Path=/first")
                self.end_headers()
                self.wfile.write(b"<main>Access checked</main>")
                return
            if gate == "advance" and "stage=granted" in self.headers.get("Cookie", ""):
                self.serve_file()
                return
            if self.server.paths.count("/first") > 4:
                self.send_error(403)
                return
            if gate == "approved" and "access=temporary" in self.headers.get("Cookie", ""):
                self.serve_file()
                return
            self.send_response(200 if document and gate != "verify-that" else 403)
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            if gate == "verify-that" or (gate not in ("structure", "hidden") and not document):
                self.send_header("cf-mitigated", "challenge")
            self.end_headers()
            if gate == "verify-that":
                self.wfile.write(b'<title>Verify that you are human</title><main><h1>Verify that you are human</h1>'
                                 b'<iframe src="about:blank"></iframe></main>')
                return
            if gate == "hidden":
                self.wfile.write(b'<script src="/cdn-cgi/challenge-platform/jsd/main.js"></script>'
                                 b'<div hidden><iframe src="/captcha"></iframe></div><main>Journal</main>')
            else:
                self.wfile.write(b'<title>Verify you are human</title><main><h1>Verify you are human</h1>'
                                 b'<iframe src="about:blank"></iframe></main>')
            return
        if self.path == "/signed?sig=expired":
            self.server.article = self.server.article.replace("sig=expired", "sig=renewed")
            self.send_response(403)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(b'{"error":"expired signature"}')
            return
        if self.path == "/entry":
            self.server.article = self.server.unlocked
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<title>Journal</title><main>Access granted</main>")
            return
        article = self.path == "/article"
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html" if article else "application/pdf")
        self.end_headers()
        source = self.server.article
        if article and self.server.processing:
            self.server.processing = False
            source = """<title>Just a moment...</title><main>Processing</main>
                <script>setTimeout(()=>location.reload(),950)</script>"""
        self.wfile.write(source.encode() if article else
                         b"%PDF-paper" if self.path == self.server.valid else b"missing")


def visit(home, site):
    port = site.server_port
    site.processing = False
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_ARTICLE_PORT=str(port), AI4LD_TEST_DROP_NATIVE_RECEIPT="1",
               AI4LD_TEST_URL=f"http://127.0.0.1:{port}/unused")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    _, cli = offline_cli(home, env)
    subprocess.run([CALLER, "--ignored", "--exact", "web_completion_article", "--nocapture"],
                   cwd=home, env=env, check=True)
    paper = cli("library", "show", "10.1234/recovery")["paper_id"]
    with desktop(home, env) as ui:
        report = cli("library", "web-complete", paper, "--wait")
        print(report, site.paths)
        assert site.paths == ["/article"]
        site.paths.clear()
        task = cli("material", "body", paper)
        done = cli("material", "wait", task["acquisition_id"])
        print(done, site.paths)
        assert site.paths == ["/" + p for p in ("first", "second", "full")]
        assert [a["field"] for a in done["attempts"]] == [
            "citation_pdf_url", "citation_pdf_url", "fulltext_pdf_url"]
        body = done["material"]
        assert cli("material", "list", paper)["items"] == [body]
        assert Path(body["path"]).read_bytes() == b"%PDF-paper"
        def replace(body):
            receipt = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])
            return cli("material", "wait", receipt["acquisition_id"])

        site.paths.clear()
        site.gate = "challenge"
        site.valid = "/second"
        alternate = replace(body)
        assert site.paths == ["/first", "/second"], site.paths
        assert alternate["attempts"][1]["pdf_accepted"]
        body = alternate["material"]
        site.paths.clear()
        site.valid = "/first"
        receipt = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])
        task_id = receipt["acquisition_id"]
        def waiting():
            status = cli("material", "status", task_id)
            assert not status["settled"], (status, site.paths)
            return status.get("intervention")
        wait_for(waiting)
        request = waiting()
        assert site.paths == ["/first", "/second", "/full", "/first"], site.paths
        assert cli("material", "cancel", task_id)["accepted"]
        cancelled = cli("material", "wait", task_id)
        assert cancelled["state"] == "cancelled" and cancelled["writer_closed"] and cancelled["settled"]
        assert not cancelled.get("intervention") and not cancelled["warnings"]
        assert cancelled["attempts"][0]["access"][-1]["result"] == "stopped"
        assert cli("material", "list", paper)["items"] == [body]
        assert site.paths == ["/first", "/second", "/full", "/first"]
        site.paths.clear()
        task_id = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])["acquisition_id"]
        wait_for(waiting)
        request = waiting()
        site.gate = "approved"
        ui.step(f"swap {request['page']['id']}")
        done = cli("material", "wait", task_id)
        print("GET recovery", done, site.paths)
        assert done == cli("material", "status", task_id)
        assert done["attempts"][1]["access"] == [
            {"status": 403, "reason": "denied", "result": "stopped"}]
        assert "access" not in done["attempts"][2] and done["attempts"][2]["failure"]["kind"] == "invalid_body"
        assert done["material"]["version_evidence"]["index"] == 0 and done["fallback"]
        assert done["attempts"][0]["access"] == [
            {"status": 403, "reason": "challenge_header", "result": "resumed"}]
        assert all(secret not in str(done) for secret in ("/first", "temporary", "Verify you are human"))
        assert done["state"] == "succeeded" and done["attempts"][0]["pdf_accepted"]
        body = done["material"]
        assert Path(body["path"]).read_bytes() == b"%PDF-native"
        assert site.paths == ["/first", "/second", "/full", "/first", "/first", "/first"]
        site.paths.clear()
        site.gate = "loop"
        failed = replace(body)
        print("same context", failed, site.paths)
        assert failed["state"] == "failed" and site.paths.count("/first") == 3
        assert cli("material", "list", paper)["items"] == [body]
        site.paths.clear()
        site.gate = "rotate"
        rotated = replace(body)
        print("rotating verification address", rotated, site.paths)
        assert rotated["state"] == "failed" and "token=" not in str(rotated)
        assert [p for p in site.paths if p.startswith("/verify?")] == [
            "/verify?token=1", "/verify?token=1", "/verify?token=2"]
        assert [event["result"] for event in rotated["attempts"][0]["access"]] == ["resumed", "stopped"]
        site.paths.clear()
        site.gate = "advance"
        done = replace(body)
        print("changed context", done, site.paths)
        assert done["state"] == "succeeded" and site.paths.count("/first") == 5
        body = done["material"]
        assert alternate["attempts"][0]["access"] == [
            {"status": 403, "reason": "challenge_header", "result": "deferred"}]
        assert [event["result"] for event in failed["attempts"][0]["access"]] == ["resumed", "stopped"]
        assert [event["result"] for event in done["attempts"][0]["access"]] == ["resumed", "resumed"]
        for manual in (False, True):
            site.paths.clear()
            site.gate = "structure" if manual else "attachment"
            task_id = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])["acquisition_id"]
            if manual:
                wait_for(waiting)
                request = waiting()
                site.gate = "attachment"
                ui.step(f"swap {request['page']['id']}")
            done = cli("material", "wait", task_id)
            print("verification GET attachment", done, site.paths)
            assert done["state"] == "succeeded" and not done.get("intervention")
            assert done["attempts"][0]["access"][0]["reason"] == ("challenge_page" if manual else "challenge_header")
            assert site.paths == ["/first", "/second", "/full"] + ["/first"] * (3 if manual else 2)
            body = done["material"]
            assert Path(body["path"]).read_bytes() == b"%PDF-native"
        site.gate = "verify-that"
        site.paths.clear()
        task_id = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])["acquisition_id"]
        wait_for(waiting)
        assert site.paths == ["/first", "/second", "/full", "/first"]
        assert cli("material", "cancel", task_id)["accepted"]
        assert cli("material", "wait", task_id)["state"] == "cancelled"
        site.gate = "hidden"
        site.paths.clear()
        blocked = replace(body)
        assert blocked["state"] == "failed" and site.paths.count("/first") == 1
        assert blocked["attempts"][0]["access"] == [{"status": 403, "reason": "denied", "result": "stopped"}]
        # The site's limit also covers the alternate and verification.
        # Access progress cannot turn another DOI into the requested file.
        site.gate = "conflict"
        site.paths.clear()
        blocked = replace(body)
        print("conflicting recovery", site.delay, blocked, site.paths)
        assert site.delay >= 1 and site.paths[:6] == [
            "/first", "/second", "/full", "/first", "/first", "/doi/pdf/10.1234/other"]
        assert blocked["state"] == "failed" and not blocked["material"]
        attempt = blocked["attempts"][0]
        assert attempt["access"] == [{"status": 503, "reason": "challenge_header", "result": "resumed"}]
        assert attempt["failure"]["kind"] == "invalid_body"
        assert cli("material", "list", paper)["items"] == [body]
        site.gate = False

        site.paths.clear()
        site.valid = "/stable"
        site.article = """<title>Article</title><meta name=citation_doi content="10.1234/recovery">
        <meta name=citation_pdf_url content="/download"><meta name=citation_pdf_url content="/10.1234/another">
        <meta name=citation_abstract content="Do not collect"><meta name=citation_date content="2026">
        <article>Article <a href="/download">Supplementary information</a>
        <section class="related-articles"><a href="/other">PDF</a></section>
        <div data-doi="10.1234/other"><a href="/foreign">Download PDF</a></div>
        <a title="Download PDF" href="./stable" download>Get file</a></article>"""
        done = replace(body)
        print("refresh", done, site.paths)
        assert site.paths == ["/first", "/second", "/full", "/article", "/stable"]
        body = done["material"]
        assert body["version_evidence"]["rule"] == "P4"
        book = cli("library", "show", paper, "--abstract")["bibliography"]
        assert not book.get("abstract_text") and not book["dates"]
        assert book["discovery"][-1]["value"]["pdf"]["locations"][-1]["url"].endswith("/stable")
        site.paths.clear()
        body = replace(body)["material"]
        assert site.paths == ["/first", "/second", "/full", "/stable"]
        site.paths.clear()
        site.valid = "/signed?sig=ephemeral"
        site.article = """<title>Article</title><meta name=citation_doi content="10.1234/recovery">
        <meta name=citation_pdf_url content="/signed?sig=another">
        <article>Article <a href="/signed?sig=another">Entire issue</a>
        <a download href="/signed?sig=ephemeral">Download PDF</a></article>"""
        done = replace(body)
        print("signed", done)
        assert site.paths[-2:] == ["/article", site.valid]
        body = done["material"]
        book = cli("library", "show", paper)["bibliography"]
        assert "ephemeral" not in str([done, book])
        facts = book["discovery"][-1]["value"]["pdf"]
        assert facts["coverage"] == "partial" and "refresh_document" in facts["limitations"]
        site.paths.clear()
        site.article = site.article.replace("sig=ephemeral", "sig=expired")
        site.valid = "/signed?sig=renewed"
        done = replace(body)
        assert site.paths[-4:] == ["/article", "/signed?sig=expired", "/article", site.valid]
        body = done["material"]
        assert done["state"] == "succeeded" and "sig=" not in str([done, cli("library", "show", paper)])

        # Microbiology Society download controls, repeated for narrow and wide layouts.
        form = """<div class="download-pdf"><form class="ft-download-content__form--pdf"
            action="{url}" target="{target}" method="{method}">
            <input type="hidden" name="once" value="active + only">
            <input name="omit" disabled>
            <button type="submit" name="format" value="pdf">Download PDF</button>
            </form></div>"""
        fields = "once=active+%2B+only&format=pdf"
        for method, target in [("POST", "body"), ("GET", "_self"), ("POST", "_blank")]:
            site.forms = []
            site.paths.clear()
            link = f"http://localhost:{port}/submit" if target == "_blank" else "/submit"
            control = form.format(method=method, target=target, url=link)
            site.article = ('<title>Article</title><meta name="citation_doi" content="10.1234/recovery">'
                            '<article>Journal article' + control * 2 + '<iframe name="body"></iframe></article>')
            done = replace(body)
            print("native", method, target, done["state"], len(site.forms))
            assert site.paths[-1] == "/article"
            assert len(site.forms) == 1
            verb, url, data, referer = site.forms[0]
            assert verb == method and referer == f"http://127.0.0.1:{port}/" + ("" if target == "_blank" else "article")
            if method == "GET":
                assert url == "/submit?" + fields
            else:
                assert url == "/submit" and data == fields.encode()
            assert done["state"] == "succeeded" and done["attempts"][-1]["field"] == "article_action"
            body = done["material"]
            assert Path(body["path"]).read_bytes() == b"%PDF-native"
            assert "once" not in str([done, cli("library", "show", paper)])
            site.forms.clear()
            site.article = site.article.replace("active + only", "different", 1)
            ambiguous = replace(body)
            assert not site.forms and not ambiguous["material"]
        login = "<title>Sign in</title><form><input type=password><button>Log in</button></form>"
        site.article = login
        site.paths.clear()
        blocked = replace(body)
        assert blocked["error"]["kind"] == "access_conflict" and "没有默认" in blocked["error"]["message"]
        assert site.paths.count("/article") == 1
        _, access = access_cli(home, env)
        service, = access("add", "--direct", f"http://entry.test:{port}/entry")["services"]
        access("map", service["id"], "--issn", "0028-0836")
        site.unlocked = login
        site.paths.clear()
        blocked = replace(body)
        assert blocked["error"]["kind"] == "access_conflict"
        assert site.paths[-3:] == ["/article", "/entry", "/article"]
        site.unlocked = ARTICLE.replace("/full", "/granted?sig=temporary")
        site.valid = "/granted?sig=temporary"
        site.paths.clear()
        done = replace(body)
        print("recovered", done["state"])
        assert site.paths[-4:] == ["/article", "/entry", "/article", site.valid]
        body = done["material"]
        assert "temporary" not in str(done)
        assert "dropped native receipt" in list(ui.events.queue)
        challenge = '<title>Verify you are human</title><main><h1>Verify you are human</h1></main>'
        for outcome in ("cancel", "processing", "login"):
            site.article = challenge
            site.paths.clear()
            task = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])["acquisition_id"]
            def pending():
                status = cli("material", "status", task)
                assert not status["settled"], status
                return status.get("intervention")
            wait_for(pending)
            request = pending()
            assert not request["presented"] and "/entry" not in site.paths
            if outcome == "cancel":
                assert cli("material", "cancel", task)["accepted"]
                assert cli("material", "wait", task)["state"] == "cancelled"
                assert cli("material", "list", paper)["items"] == [body]
            else:
                site.article = login if outcome == "login" else site.unlocked
                site.processing = outcome == "processing"
                ui.step(f"swap {request['page']['id']}")
                done = cli("material", "wait", task)
                assert done["state"] == "succeeded" and not done.get("intervention")
                body = done["material"]
                expected = ["/article", "/article"]
                if outcome == "login":
                    expected.append("/entry")
                assert site.paths.count("/entry") == (outcome == "login")
                expected.extend(["/article", site.valid])
                assert site.paths[-len(expected):] == expected, site.paths
            stale = subprocess.run([DESKTOP.parent / "target/debug/ai4ld", "material", "review",
                                    task, request["id"], request["revision"]],
                                   cwd=home, env=env, text=True, capture_output=True, timeout=5)
            assert stale.returncode == 1 and json.loads(stale.stderr)["code"] == "access_conflict"

        # Neither a login nor a verification response can replay a POST.
        header = '<title>Article</title><meta name=citation_doi content="10.1234/recovery"><article>Article'
        for url, reason in [("/denied", "login"), ("/challenge", "challenge_header")]:
            site.paths.clear()
            site.forms.clear()
            site.article = header + form.format(url=url, target="_self", method="POST") + '</article>'
            blocked = replace(body)
            assert blocked["state"] == "failed" and len(site.forms) == 1
            assert site.forms[0][:2] == ("POST", url) and "/entry" not in site.paths and url not in site.paths
            assert blocked["attempts"][-1]["access"] == [{"status": 200, "reason": reason, "result": "stopped"}]
        site.paths.clear()
        site.forms.clear()
        site.article = header + form.format(url="/submit", target="_self", method="POST") + '</article>'
        gate = home / "hold-native"
        gate.touch()
        try:
            task = cli("material", "body", paper, "--replace", body["material_id"], body["original_id"])["acquisition_id"]
            wait_for(lambda: (home / "native-completed").is_file())
            assert cli("material", "cancel", task)["accepted"]
            late = cli("material", "wait", task)
            assert late["cancel_requested"] and late["state"] == "succeeded" and len(site.forms) == 1
            body = late["material"]
            assert Path(body["path"]).read_bytes() == b"%PDF-native"
        finally:
            gate.unlink()

        other = access("add", "--direct", f"http://entry.test:{port}/alternate-service")["services"][-1]["id"]
        access("map", other, "--issn", "0036-8075")
        site.article = login
        site.paths.clear()
        conflict = replace(body)
        assert conflict["error"]["kind"] == "access_conflict" and "多个" in conflict["error"]["message"]
        assert "/entry" not in site.paths and "/alternate-service" not in site.paths
        assert cli("material", "list", paper)["items"] == [body]
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Journal) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    server.paths = []
    server.article = ARTICLE
    server.valid = "/full"
    server.gate = False
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        visit(Path(root) / "home", server)
    finally:
        server.shutdown()
print("PASS", EVIDENCE)
