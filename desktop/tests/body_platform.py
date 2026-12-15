"""Host-specific PDF controls in a real document. Only the address used for discovery is simulated."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading

from browser import CALLER, EVIDENCE, TEMP_ROOT, desktop
from session import offline_cli


class Publisher(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/https/doi.org/10.1234/"):
            self.send_response(302)
            self.send_header("Location", self.server.destination)
            self.end_headers()
            return
        if self.path == "/favicon.ico":
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "application/pdf" if self.path.endswith(("/body", "/pdfft")) else "text/html")
        self.end_headers()
        self.wfile.write(b"%PDF-test" if self.path.endswith(("/body", "/pdfft")) else self.server.html.encode())


def run(home, site):
    port = site.server_port
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_PDF_PORT=str(port), AI4LD_TEST_ARTICLE_HOSTS="1",
               AI4LD_TEST_URL=f"http://127.0.0.1:{port}/unused")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    _, cli = offline_cli(home, env)
    subprocess.run([CALLER, "--ignored", "--exact", "web_completion_article", "--nocapture"],
                   cwd=home, env=env, check=True)
    paper = cli("library", "show", "10.1234/recovery")["paper_id"]

    def collect(host, html, path="/article-page", expected="/body"):
        site.paths = []
        site.destination = f"http://127.0.0.1:{port}/https/{host}{path}"
        site.html = ('<title>Article</title><meta name="citation_doi" content="10.1234/recovery">'
                     '<article>Article ' + html + '</article>')
        web = cli("library", "web-complete", paper, "--wait")["web"]
        print(host, site.paths, web["problem"])
        assert site.paths == [f"/https/{host}{path}"] and web["problem"] is None
        pdf = web["pdf"]
        urls = [entry["url"] for entry in pdf["locations"] if entry["kind"] == "pdf"]
        assert urls == ([f"https://{host}" + expected] if expected else []), pdf
        return pdf["platform"]

    with desktop(home, env) as ui:
        pii = "S1234567812345678"
        article = "/https/www.sciencedirect.com/science/article/pii/" + pii
        site.paths = []
        site.destination = f"http://127.0.0.1:{port}{article}"
        site.html = ('<title>Article</title><meta name="citation_doi" content="10.1234/recovery">'
                     f'<article>Article<a href="/science/article/pii/{pii}/pdfft?download=true">'
                     'Supplementary information</a></article>')
        task = cli("material", "body", paper)
        done = cli("material", "wait", task["acquisition_id"])
        print("PII", site.paths, done["state"])
        assert site.paths == [article, article + "/pdfft"]
        body = done["material"]
        assert body["version_evidence"]["rule"] == "R024" and len(done["attempts"]) == 1
        cli("material", "remove", paper, body["material_id"], body["original_id"])
        nature = '<a data-track-action="download pdf" href="/body">Read</a>'
        collect("www.nature.com", '<div class="related-articles">' + nature.replace("/body", "/other")
                + '</div>' + nature)
        body = cli("material", "body", paper, "--wait")
        assert site.paths[-1] == "/https/www.nature.com/body" and len(site.paths) == 2
        assert Path(body["path"]).read_bytes() == b"%PDF-test"
        for host, control in [
            ("jamanetwork.com", '<a id="pdf-link" data-article-url="/body">Read</a>'),
            ("www.emerald.com", '<a class="intent_pdf_link" href="/body">Read</a>'),
            ("www.degruyterbrill.com", '<a class="downloadPdf" href="/body">Read</a>'),
            ("elifesciences.org", '<div class="article-download-list"><a title="Read PDF" href="/body">Read</a></div>'),
            ("opg.optica.org", '<a id="link-pdf" href="/body">Read</a>'),
        ]:
            collect(host, control)
        for host in ("pubs.acs.org", "pubs.aip.org", "academic.oup.com", "rupress.org",
                     "ashpublications.org", "arvojournals.org", "pubs.geoscienceworld.org"):
            collect(host, '<a class="article-pdfLink" href="/body">Read</a>')
        collect("journal.example", nature, expected=None)
        collect("epubs.siam.org", '<a href="/doi/epdf/10.1234/another">Read</a>'
                '<a href="/doi/epdf/10.1234/recovery">Read</a>', expected="/doi/epdf/10.1234/recovery")
        ref = '<a href="/Citation/Download?resourceType=3&amp;resourceId=289056">Cite</a>'
        assert collect("academic.oup.com", ref, expected=None) == {"resource": "289056"}
        assert collect("pubs.acs.org", ref + ref.replace("289056", "289066"), expected=None) is None
        path = "/science/article/pii/" + pii
        toolbar = f'<nav><a href="{path}/pdfft">View</a><a href="{path}1/pdfft">View</a></nav>'
        assert collect("www.sciencedirect.com", toolbar, path, path + "/pdfft") == {"pii": pii}
        state = '{"article":{"pdfDownload":{"urlMetadata":"/body"}},"url":"/other"}'
        collect("www.sciencedirect.com", f'<script type="application/json">{state}</script>', path)
        collect("www.sciencedirect.com", f'<script>window.article=({state}).article</script>', path)
        # A different record registered at the publisher. Only a verified
        # publisher Meta on this same registered host proves the version.
        session = cli("search", "session", "create")["session_id"]
        doi = "10.1234/registered"
        entry = "https://www.nature.com/articles/registered"
        row = dict(DOI=doi, type="journal-article", title=["Registered article"],
                   abstract="<p>Registered</p>", resource={"primary": {"URL":entry}})
        subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                       env={**env, "AI4LD_SAMPLE_SESSION": session, "AI4LD_SAMPLE_CROSSREF": json.dumps([row])},
                       check=True, timeout=15)
        candidate = cli("search", "candidates", session)[0]["candidate_id"]
        selected = cli("search", "select", session, candidate)[0]
        if selected.get("completion_id"):
            cli("completion", "wait", selected["completion_id"])
        paper = selected["paper_id"]
        site.destination = f"http://127.0.0.1:{port}/https/www.nature.com/articles/registered"
        header = f'<title>Article</title><meta name="citation_doi" content="{doi}">'
        meta = '<meta name="citation_pdf_url" content="/body"><article>Article</article>'
        site.html = header + meta
        site.paths.clear()
        body = cli("material", "body", paper, "--wait")
        assert site.paths == ["/https/www.nature.com/articles/registered", "/https/www.nature.com/body"]
        assert body["version_evidence"]["version_of_record"] and body["version"] == "publishedVersion"
        for role in ("supplementary information", "Book Chapter", "preprint", "entire issue"):
            site.html = header + f'<meta name="citation_type" content="{role}">' + meta
            web = cli("library", "web-complete", paper, "--wait")["web"]
            assert not any(l["kind"] == "pdf" for l in web["pdf"]["locations"])
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Publisher) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        run(Path(root), server)
    finally:
        server.shutdown()
print("PASS", EVIDENCE)
