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
<div id="abstract"><h2 class="section-title">Abstract</h2><hr class="thick">
<div class="section-content"><div><div class="abstract">Archive abstract.</div></div></div></div>"""

NATURE = """<title>Journal article</title><meta name="citation_doi" content="10.1234/recovery">
<main class="c-article-main-column"><article><div class="c-article-body">
<section aria-labelledby="Abs1"><div id="Abs1-section" class="c-article-section">
<h2 id="Abs1">Abstract</h2><div id="Abs1-content" class="c-article-section__content">
<p>Evidence from the current publication.</p></div></div></section>
<section class="c-article-recommendations" aria-labelledby="inline-recommendations">
<article class="c-article-recommendations-card"><div class="abstract">Another article</div></article>
</section></div></article></main>"""

IEEE = """<title>Journal article</title><main>
<xpl-document-abstract><section class="document-abstract">
<div class="abstract-mobile-div">Abstract: Preview…</div>
<div class="abstract-desktop-div"><div class="abstract-text">
<h2>Abstract:</h2><div>Evidence from the current publication.</div></div>
<div class="stats-document-abstract-doi">
<a href="https://doi.org/10.1234/recovery">10.1234/recovery</a></div></div>
</section></xpl-document-abstract>
<aside><a href="https://doi.org/10.1234/other">Related work</a></aside>
<button class="xpl-btn-pdf">PDF</button></main>"""


LONG_PDF = "https://journal.example/" + "a" * 4096 + ".pdf"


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
                self.server.mode = "resolver" if mode == "login" else "open"
            body = "<title>Journal</title><main>Research archive</main>"
        elif mode=="title":
            body = ARTICLE.replace("Journal article", "Too many requests in distributed systems")
        elif mode=="steps" and self.path=="/article":
            body = """<title>Journal</title><div class="h-captcha">Verify</div>
                <script>setTimeout(()=>{
                  document.querySelector('.h-captcha').remove();
                  document.title='Just a moment...'; fetch('/processing')
                },950);
                setTimeout(()=>location.replace('/resolved'),2150)</script>"""
        elif mode=="inline-login" and self.path=="/article":
            body = """<title>Journal</title><div class="h-captcha">Verify</div>
                <script>fetch('/approval').then(() => {
                  document.title = 'Sign in';
                  document.body.innerHTML = '<form><input type=password><button>Log in</button></form>';
                })</script>"""
        elif mode=="challenge":
            body = """<title>Journal</title><meta name="citation_doi" content="10.1234/recovery">
                <aside><form><input type="password"></form></aside>
                <div class="h-captcha">Complete verification</div>
                <main style="padding-top:70px"><h1>Verify you are human</h1><p>Confirm access to this article.</p>
                <form id="challenge-form"><button type="button" style="position:absolute;left:0;top:0;width:180px;height:70px"
                onclick="window.open('/confirm')">Verify</button></form></main>""" + paint_signal(button=True).decode()
        elif mode=="marked" and self.path == "/article":
            # Even an apparent DOI match from the challenged document cannot qualify.
            body = ARTICLE.replace("Evidence from the current publication.", "Interstitial") + """
                <script>setTimeout(() => location.replace('/resolved'), 550)</script>"""
        elif mode=="nature":
            body = NATURE
        elif mode=="nature-related":
            body = NATURE.replace(">Abstract</h2>", ">Introduction</h2>")
        elif mode in ("ieee", "marked"):
            body = IEEE
        elif mode=="ieee-wrong":
            body = IEEE.replace("10.1234/recovery", "10.1234/different").replace(
                "10.1234/other", "10.1234/recovery")
        elif mode=="pubmed":
            body = """<meta name="citation_doi" content="10.1234/recovery">
                <meta name="citation_date" content="2012 May">
                <main class="article-details"><div class="abstract"><h2>Abstract</h2>
                <div class="abstract-content">Journal abstract</div></div></main>"""
        elif mode=="pmc":
            body = """<meta name="citation_doi" content="10.1234/recovery">
                <meta name="citation_publication_date" content="2012 Nov 26">
                <main><article><section class="main-article-body"><section class="abstract">
                <h2>Abstract</h2><p>Journal abstract</p></section></section></article></main>"""
        elif mode=="resolver" and self.path == "/article":
            body = """<script>location.replace('/resolved')</script>"""
        elif mode=="resolver":
            body = """<meta name="citation_doi" content="10.1234/recovery">
            <article><div class="Abstracts"><div class="abstract"><h2>Abstract</h2>
            <p>Evidence from the current publication.</p></div></div></article>
            <div class="citing-articles"><div class="abstract">Citing article</div></div>"""
        elif mode in ("pending", "pending-wrong") and self.path == "/article":
            body = """<title>Archive</title><script>
              setTimeout(() => location.replace('/resolved'), 400)
              </script>"""
        elif mode=="pending-wrong":
            body = ARTICLE.replace("10.1234/recovery", "10.1234/different")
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
        elif mode == "long":
            # Same article, including repeated desktop/mobile links and an independent late PDF.
            body = ARTICLE.replace("Evidence from the current publication.", "摘要。" * 8000).replace(
                "</article>", '<a download href="/copy.pdf">Download PDF</a>' * 65
                + f'<a target="_blank" href="{LONG_PDF}">PDF</a></article>')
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
        status = 403 if mode=="forbidden" else 200
        if self.path == "/article" and mode in ("pending", "pending-wrong"):
            status = 203 if mode=="pending" else 202
        self.send_response(status)
        if mode == "marked" and self.path == "/article":
            self.send_header("cf-mitigated", "challenge")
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
        if BACKGROUND:
            site.mode = "marked"
            evidence = cli("library", "web-complete", paper, "--wait")["web"]
            assert site.paths.count("/article") == site.paths.count("/resolved") == 1, site.paths
            assert evidence["abstract_result"] == "collected", evidence
            assert "refresh_document" in evidence["pdf"]["limitations"]
            book = cli("library", "show", paper, "--abstract")["bibliography"]
            assert book["abstract_text"]["value"] == "Evidence from the current publication."
            site.mode = "steps"
            site.paths.clear()
            resumed = cli("library", "web-complete", paper, "--wait")["web"]
            assert resumed["problem"] is None and resumed["abstract_result"] == "already_present", resumed
            assert site.paths.count("/article") == site.paths.count("/processing") == site.paths.count("/resolved") == 1
            site.mode = "title"
            site.paths.clear()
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
        if BACKGROUND:
            # A verified challenge can expose a login in the original document.
            site.mode = "inline-login"
            cid = cli("library", "web-complete", paper)["completion_id"]
            wait_for(lambda: cli("completion", "status", cid)["web"].get("intervention"))
            site.approved.set()
            assert cli("completion", "wait", cid)["web"]["problem"] == "no_default_service"
            assert site.paths.count("/article") == 2 and "/entry" not in site.paths
        service, = access("add", "--direct", f"http://entry.test:{port}/entry")["services"]
        sid=service["id"]
        access("map",sid,"--issn","0028-0836")
        if BACKGROUND:
            # A replacement login must use the same single service recovery as a direct login.
            site.mode = "challenge"
            start = len(site.paths)
            cid = cli("library", "web-complete", paper)["completion_id"]
            wait_for(lambda: cli("completion", "status", cid)["web"].get("intervention"))
            request = cli("completion", "status", cid)["web"]["intervention"]
            site.mode = "login"
            ui.step(f"swap {request['page']['id']}")
            resumed = cli("completion", "wait", cid)["web"]
            assert resumed["problem"] is None and resumed["abstract_result"] == "already_present", resumed
            assert [p for p in site.paths[start:] if p in ("/article", "/entry", "/resolved")] == [
                "/article", "/article", "/entry", "/article", "/resolved"]
        site.paths.clear()
        site.mode="forbidden"
        assert complete()["problem"] == {"http":403}
        assert "/entry" not in site.paths
        site.mode="login"
        result=complete()
        assert result["problem"] is None and result["abstract_result"]=="already_present"
        assert [p for p in site.paths if p in ("/article","/entry","/resolved")] == [
            "/article", "/article", "/entry", "/article", "/resolved"]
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
        for mode, expected in [("nature", "already_present"), ("nature-related", "missing"),
                               ("archive", "already_present"), ("archive-related", "missing"),
                               ("archive-duplicate", "missing")]:
            site.mode = mode
            evidence = complete()
            assert evidence["problem"] is None and evidence["abstract_result"] == expected, evidence
        for mode, expected in [("resolver", None), ("pending", None), ("pending-wrong", "identity_unconfirmed")]:
            site.mode = mode
            start = len(site.paths)
            evidence = cli("library", "web-complete", paper, "--wait")["web"]
            assert evidence["problem"] == expected, evidence
            if expected is None:
                assert evidence["abstract_result"] == "already_present"
            assert [p for p in site.paths[start:] if p in ("/article", "/resolved")] == ["/article", "/resolved"]
        site.mode = "ieee-wrong"
        assert complete()["problem"] == "identity_unconfirmed"
        for mode, kind, date in [("pubmed", "source_date", {"month":[2012,5]}),
                                 ("pmc", "published", {"day":[2012,11,26]})]:
            site.mode = mode
            evidence = complete()
            assert evidence["abstract_result"] == "already_present"
            assert [(d["kind"], d["date"]) for d in evidence["dates"]] == [(kind, date)]
        site.mode="visible"
        visible=complete()
        assert visible["pdf"]["coverage"] == "missing"
        assert visible["abstract_result"]=="already_present"
        assert visible["dates"][0]["kind"]=="accepted" and visible["dates"][0]["date"]=={"day":[2024,2,3]}
        site.mode = "long"
        long_page = complete()
        assert long_page["abstract_result"] == "already_present"
        urls = [link["url"] for link in long_page["pdf"]["locations"]]
        assert LONG_PDF in urls and sum(url.endswith("/copy.pdf") for url in urls) == 1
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
