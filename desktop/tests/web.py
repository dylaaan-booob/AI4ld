"""Real CEF and CLI with an isolated article and service."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import select
import subprocess
import tempfile
import threading

from browser import BACKGROUND, CALLER, EVIDENCE, TEMP_ROOT, desktop, wait_for, access_cli, paint_signal, wait_for_button

# Structural excerpts from the public pages in docs/research/verification-web.md.
# All article text and identifiers are local substitutes.
ARTICLE = """<title>Journal article</title><meta name="citation_doi" content="10.1234/recovery">
<meta name="dc.identifier" content="doi:10.1234/recovery">
<meta name="citation_pdf_url" content="https://journal.example/body.pdf">
<meta name="citation_online_date" content="2024/02/29">
<meta name="citation_publication_date" content="2024-04">
<article>Journal article<div class="abstract-group">
<section class="article-section__abstract"><h3>Abstract</h3>
<div><p>Evidence from the current publication.</p></div></section></div></article>"""

EUROPE = """<title>Archive</title><meta name="citation_doi" content="10.1234/recovery">
<ul><li><a class="abstract">Abstract</a></li></ul>
<div id="abstract"><h2>Abstract</h2><hr><div class="abstract">Archive abstract.</div></div>"""


class Journal(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        mode = self.server.mode
        body = ARTICLE
        if self.path == "/confirm":
            body = """<title>Archive verification</title><h1>Access check</h1>
                <script>if (opener) fetch('/approval').then(() => {
                  opener.location = '/article'; window.close();
                })</script>""" + paint_signal().decode()
        elif self.path == "/approval":
            assert self.server.approved.wait(20)
        elif self.path == "/entry":
            assert self.server.release.wait(20)
            if mode != "persistent":
                self.server.mode="open"
            body = "<title>Journal</title><main>Research archive</main>"
        elif mode=="challenge":
            body = """<title>Journal</title><meta name="citation_doi" content="10.1234/recovery">
                <aside><form><input type="password"></form></aside>
                <div class="h-captcha">Complete verification</div>
                <main style="padding-top:70px"><h1>Verify you are human</h1><p>Confirm access to this article.</p>
                <form id="challenge-form"><button type="button" style="position:absolute;left:0;top:0;width:180px;height:70px"
                onclick="window.open('/confirm')">Verify</button></form></main>""" + paint_signal(button=True).decode()
        elif mode=="archive":
            intro, content = EUROPE.split('<div id="abstract">')
            body = intro + "<script>setTimeout(() => document.body.insertAdjacentHTML('beforeend', " + json.dumps('<div id="abstract">' + content) + "), 250)</script>"
        elif mode=="archive-related":
            body = EUROPE.replace("<ul>", "<aside><ul>") + "</aside>"
        elif mode=="archive-duplicate":
            body = EUROPE + EUROPE.replace("Archive abstract.", "Another paper.")
        elif mode=="visible":
            body = """<title>Journal article</title>
              <meta name="citation_doi" content="10.1234/recovery">
              <article><h1>Journal article</h1><section id="abstract">
              <h2>Abstract</h2><p>The visible abstract of the current article.</p></section>
              <p>Accepted <time datetime="2024-02-03">3 February 2024</time></p>
              <aside><div class="abstract">Another article</div></aside></article>"""
        elif mode=="pdf":
            body = ARTICLE.replace("body.pdf", "private.pdf?X-Amz-Signature=temporary").replace("</article>", """
              <a href="https://journal.example/usable.pdf">Download PDF</a>
              <aside><a href="/other.pdf">PDF</a></aside>
              <form action="/once?token=temporary"><button>PDF</button></form>
              <a href="/supplement.pdf">PDF</a></article>""")
        elif mode=="optional":
            body = ARTICLE.split("<article>")[0] + "<div>Journal article</div>" + "<aside><form><input type=password></form></aside>"
        elif mode=="wrong":
            body = ARTICLE.replace("10.1234/recovery", "10.1234/different")
        elif mode=="dates":
            body = ARTICLE.replace("article-section__abstract", "unrelated").replace("2024/02/29", "2023/02/29").replace("2024-04", "2023")
        elif mode in ("login", "persistent"):
            body = "<title>Sign in</title><form><input type=password><button>Log in</button></form>"
        self.send_response(403 if mode=="forbidden" else 200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(body.encode())


def visit(home, site):
    port = site.server_port
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_ARTICLE_PORT=str(port), AI4LD_TEST_URL=f"http://127.0.0.1:{port}/unused")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    command, access = access_cli(home, env)

    def cli(*args):
        result = subprocess.check_output([command[0], *args], cwd=home, env=env, timeout=20)
        print(args, result.decode())
        return json.loads(result)

    subprocess.run([CALLER, "--ignored", "--exact", "web_completion_article", "--nocapture"],
                   cwd=home, env=env, check=True)
    paper = cli("library", "show", "10.1234/recovery")["paper_id"]
    with desktop(home, env) as ui:
        report = cli("library", "web-complete", paper, "--wait")
        assert site.paths.count("/article") == 1, site.paths
        assert report["state"] == "completed"
        book = cli("library", "show", paper, "--abstract")["bibliography"]
        pdf = report["web"]["pdf"]
        assert pdf["coverage"] == "found"
        assert pdf["source"]["provider"] == "web"
        assert pdf["target"] == {"doi":"10.1234/recovery"}
        assert pdf["source"]["observed_at"] == report["web"]["observed_at"]
        assert [l["url"] for l in pdf["locations"] if l["kind"]=="pdf"] == ["https://journal.example/body.pdf"]
        assert book["discovery"][-1]["value"]["pdf"] == pdf
        assert book["abstract_text"]["value"] == "Evidence from the current publication."
        assert [(d["event"]["kind"], d["event"]["date"]) for d in book["dates"]] == [
            ("published_online", {"day": [2024, 2, 29]}), ("published", {"month": [2024, 4]})]
        assert not ui.view()["tabs"]
        site.mode="challenge"
        with subprocess.Popen([command[0],"library","web-complete",paper,"--wait"],cwd=home,env=env,
                              text=True, stdout=subprocess.PIPE,stderr=subprocess.PIPE) as sync:
            try:
                assert select.select([sync.stderr], [], [], 8)[0]
                notice=json.loads(sync.stderr.readline())
                assert notice["code"]=="intervention_required"
                cid=notice["completion_id"]
                request=cli("completion","status",cid)["web"]["intervention"]
                assert request["id"]==notice["request_id"] and not request["presented"]
                page=request["page"]["id"]
                if BACKGROUND:
                    site.mode="open"
                    ui.step(f"swap {page}")
                else:
                    cli("completion","present",cid,request["id"],request["revision"])
                    wait_for_button(ui,site,page,"/article")
                    ui.screenshot("web-intervention")
                    ui.step(f"article {page}")
                    wait_for(lambda: "/approval" in site.paths and "/painted/confirm" in site.paths)
                    ui.screenshot("web-popup")
                    site.mode="open"
                    site.approved.set()
                assert sync.wait(timeout=10)==0
                assert json.loads(sync.stdout.read())["state"]=="completed"
            finally:
                if sync.poll() is None:
                    sync.kill()
        assert site.paths.count("/article")==3 and not ui.view()["tabs"]
        site.paths.clear()
        site.mode="login"
        def complete():
            return cli("library", "web-complete", paper, "--wait")["web"]
        assert complete()["problem"] == "no_default_service"
        service, = access("add", "--direct", f"http://entry.test:{port}/entry")["services"]
        sid=service["id"]
        access("map",sid,"--issn","0028-0836")
        site.mode="forbidden"
        assert complete()["problem"] == {"http":403}
        assert "/entry" not in site.paths
        site.mode="login"
        result=complete()
        assert result["problem"] is None and result["abstract_result"]=="already_present"
        assert [p for p in site.paths if p in ("/article","/entry")] == ["/article"]*3+["/entry","/article"]
        assert access("status",sid)["page"]["original_document"]
        assert len(ui.view()["tabs"]) == 1
        site.mode="wrong"
        assert complete()["problem"] == "identity_unconfirmed"
        site.mode="dates"
        partial=complete()
        assert partial["abstract_result"]=="missing" and partial["dates_result"]=="invalid"
        assert partial["dates"][0]["date"]=={"year":2023}
        assert cli("library","show",paper)["bibliography"]["dates"][-1]["event"]["date"]=={"year":2023}
        site.mode="persistent"
        assert complete()["problem"] == "authentication_required"
        assert site.paths.count("/entry")==2

        # An independent Prepare remains live after the article withdraws its own demand.
        site.mode="login"
        site.release.clear()
        active=access("prepare",sid,"--background")["latest"]["id"]
        wait_for(lambda: site.paths.count("/entry")==3)
        cid=cli("library","web-complete",paper)["completion_id"]
        wait_for(lambda: cli("completion","status",cid)["web"]["preparation"])
        assert cli("completion","cancel",cid)["accepted"]
        assert cli("completion","wait",cid)["state"]=="cancelled"
        assert not access("progress",active)["latest"]["settled"]
        site.release.set()
        assert access("wait",active)["latest"]["outcome"]=="Opened"
        assert site.paths.count("/entry")==3

        site.mode="optional"
        assert complete()["problem"] is None
        assert site.paths.count("/entry")==3
        other=access("add","--direct",f"http://entry.test:{port}/second")["services"][-1]["id"]
        access("map",other,"--issn","0036-8075")
        site.mode="login"
        assert set(complete()["problem"]["choose_service"])=={sid,other}
        assert site.paths.count("/entry")==3 and "/second" not in site.paths
        for mode, expected in [("archive", "already_present"), ("archive-related", "missing"),
                               ("archive-duplicate", "missing")]:
            site.mode = mode
            evidence = complete()
            assert evidence["problem"] is None and evidence["abstract_result"] == expected, evidence
        site.mode="visible"
        visible=complete()
        assert visible["pdf"]["coverage"] == "missing"
        assert visible["abstract_result"]=="already_present"
        assert visible["dates"][0]["kind"]=="accepted" and visible["dates"][0]["date"]=={"day":[2024,2,3]}
        site.mode="pdf"
        saved=complete()
        assert saved["pdf"]["coverage"]=="partial" and saved["dates"]
        reread=cli("library","show",paper)["bibliography"]
        assert reread["discovery"][-1]["value"]["pdf"]==saved["pdf"]
        assert "temporary" not in json.dumps([saved,reread]) and "private.pdf" not in json.dumps(reread)
        site.paths.clear()
        subprocess.run([CALLER, "--ignored", "--exact", "article_pdf_only", "--nocapture"],
                       cwd=home, env=env, check=True)
        assert site.paths.count("/article")==1
        assert not any("pdf" in path or "once" in path for path in site.paths)
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Journal) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    server.release=threading.Event()
    server.release.set()
    server.approved=threading.Event()
    server.paths = []
    server.mode="open"
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), server)
    finally:
        server.shutdown()
print("PASS", EVIDENCE)
