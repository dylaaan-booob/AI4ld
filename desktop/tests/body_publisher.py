"""Select real Crossref-shaped observations and acquire through the CLI."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading

from browser import DESKTOP, CALLER, EVIDENCE, TEMP_ROOT, desktop

PDF = b"%PDF-body"
SAGE = "/https/journals.sagepub.com/doi/pdf/10.1234/example"


MANUSCRIPT = b"%PDF-manuscript"
ACCEPTED = "/https/repository.example/manuscript.pdf"
# Allfold 336f47f2 tests/test_pdf_rules.py. A common DOI prefix is deliberate.
TEMPLATES = [
    ("Springer/AbC", "link.springer.com", "/content/pdf/10.1234%2FSpringer%2FAbC.pdf", "R001"),
    ("wiley", "onlinelibrary.wiley.com", "/doi/pdfdirect/10.1234/wiley?download=true", "R002"),
    ("taylor", "www.tandfonline.com", "/doi/pdf/10.1234/taylor", "R003"),
    ("siam", "epubs.siam.org", "/doi/pdf/10.1234/siam", "R039"),
    ("spie", "www.spiedigitallibrary.org", "/Proceedings/Download?urlId=10.1234%2Fspie", "R013"),
]


def work(key, article=None, **fields):
    row = dict(DOI=f"10.1234/{key}", type="journal-article", title=[key],
               abstract="<p>Abstract</p>")
    if article:
        row["resource"] = {"primary": {"URL": article}}
    return {**row, **fields}


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        if not self.server.measuring:
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        if self.path.startswith("/https/doi.org/api/handles/"):
            data = json.dumps({"values": [
                {"type": "HS_ADMIN", "data": {"value": "https://onlinelibrary.wiley.com"}},
                {"type": "URL", "data": {"value": "https://journals.sagepub.com/doi/10.1234/example"}}
            ]}).encode()
        elif self.path == ACCEPTED:
            data = MANUSCRIPT
        elif self.path == SAGE or (self.path in self.server.direct and not self.server.replace):
            data = PDF
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


def exercise(home, site):
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    (home / "AI4LD_TEST_PROVIDER_PORT").write_text(str(site.server_port))
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{site.server_port}/unused",
               AI4LD_TEST_PDF_PORT=str(site.server_port))
    cli = DESKTOP.parent / "target/debug/ai4ld-loopback"
    profile = ('(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
               f'(allow network-outbound (remote ip "localhost:{site.server_port}"))')

    def query(*args):
        return json.loads(subprocess.check_output(
            ["/usr/bin/sandbox-exec", "-p", profile, cli, *args], cwd=home, env=env, timeout=20))

    rows = [work("example")]
    for key, host, path, rule in TEMPLATES:
        rows.append(work(key, f"https://{host}/article/10.1234/{key}",
                         type="proceedings-article" if rule == "R013" else "journal-article",
                         link=[{"URL": "https://repository.example/manuscript.pdf",
                                "content-type": "application/pdf", "content-version": "am"}]))
    session = query("search", "session", "create")["session_id"]
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": session, "AI4LD_SAMPLE_CROSSREF": json.dumps(rows)},
                   check=True, timeout=15)
    with desktop(home, env) as ui:
        papers = {}
        for candidate in query("search", "candidates", session):
            selected = query("search", "select", session, candidate["candidate_id"])[0]
            if selected.get("completion_id"):
                query("completion", "wait", selected["completion_id"])
            paper = selected["paper_id"]
            detail = query("library", "show", paper, "--abstract")
            assert detail["bibliography"]["abstract_text"]
            papers[detail["title"]] = paper
        site.measuring = True
        paper = papers["example"]
        receipt = query("material", "body", paper)
        task = query("material", "wait", receipt["acquisition_id"])
        print(task, site.paths)
        assert site.paths == ["/https/doi.org/api/handles/10.1234/example", SAGE]
        assert not task["fallback"] and task["attempts"][0]["rule"] == "R005"
        assert Path(task["material"]["path"]).read_bytes() == PDF
        for key, host, path, rule in TEMPLATES:
            site.paths.clear()
            paper = papers[key]
            task = query("material", "wait", query("material", "body", paper)["acquisition_id"])
            print(key, task, site.paths)
            assert site.paths == ["/https/" + host + path]
            assert task["attempts"][0]["rule"] == rule and not task["fallback"]
            original = task["material"]
            assert original["version_evidence"]["version_of_record"]
        site.paths.clear()
        site.replace = True
        receipt = query("material", "body", paper, "--replace", original["material_id"], original["original_id"])
        task = query("material", "wait", receipt["acquisition_id"])
        print(task, site.paths)
        assert site.paths == ["/https/" + host + path, ACCEPTED]
        material = task["material"]
        assert task["fallback"] and material["material_id"] == original["material_id"]
        assert material["version"] == "am" and not material["version_evidence"]["version_of_record"]
        assert material["source"] == "https://repository.example"
        assert query("material", "list", paper)["items"] == [material]
        assert Path(material["path"]).read_bytes() == MANUSCRIPT
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    site.direct = {"/https/" + host + path for _, host, path, _ in TEMPLATES}
    site.measuring = site.replace = False
    site.paths = []
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        exercise(Path(root) / "home", site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
