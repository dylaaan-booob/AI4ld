"""Select real Crossref-shaped observations and acquire through the CLI."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading

import body_limits
import body_response
from session import loopback_cli
from browser import CALLER, EVIDENCE, TEMP_ROOT, desktop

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


SD = "/https/www.sciencedirect.com/science/article/pii/S014067362400123X/pdfft"
IEEE = "/https/ieeexplore.ieee.org/stampPDF/getPDF.jsp?tp=&arnumber=7654321&ref="
REGISTERED = "/https/www.sciencedirect.com/science/article/pii/B014067362400123X/pdfft?download=true"
SIGNED = "/https/repo.example/live?sig=temporary&b=2&a=1"
LINK = {"content-type": "application/pdf"}
# Allfold test_t15_sd_current_redirect_response_keeps_initial_source_and_actual_base.
ENTRY = SD.replace("24", "27")
BODY = "/https/www.sciencedirect.com/science/article/Files/Body.PDF?md5=AbC&pid=Keep"
PAUSE = SD.replace("24","28")
ALT = "/https/repository.example/broken"
EMBED = PAUSE + "?embed"
DIRECT = [
    (work("paused", "https://www.sciencedirect.com/science/article/pii/S014067362800123X", link=[
        {**LINK,"URL":"https://"+url[7:]} for url in [PAUSE + "?download=true", PAUSE, ALT]]),
     [PAUSE + "?download=true", ALT, EMBED, BODY], "API02"),
    (work("follow", "https://www.sciencedirect.com/science/article/pii/S014067362700123X"),
     [ENTRY + "?download=true", ENTRY + "?reader", BODY], "R024"),
    (work("moved", "https://legacy.example/article/10.1234/moved"),
     ["/https/doi.org/api/handles/10.1234/moved", "/https/www.science.org/doi/pdf/10.1234/moved"], "R014"),
    (work("foreign", "https://www.sciencedirect.com/science/article/pii/S014067362500123X"),
     [SD.replace("24", "25") + "?download=true", SD.replace("24", "26"), SD.replace("24", "25")], "R024"),
    (work("registered", "https://www.sciencedirect.com/search/12345",
          link=[{**LINK, "URL":"https://repo.example/broken"}]),
     ["/https/repo.example/broken","/https/doi.org/api/handles/10.1234/registered", REGISTERED], "R024"),
    (work("dynamic", "https://www.nature.com/articles/Dynamic",
          link=[{**LINK, "URL":"https://repo.example/expired?sig=private"}]),
     ["/https/api.crossref.org/works/10.1234%2Fdynamic",SIGNED], "API02"),
    (work("query", "https://www.sciencedirect.com/science/article",
          link=[None], reference=[{"DOI":"10.1234/example"}]),
     ["/https/doi.org/api/handles/10.1234/query","/https/api.crossref.org/works/10.1234%2Fquery", REGISTERED], "R024"),
    (work("elsevier", "https://www.sciencedirect.com/science/article",
          **{"alternative-id": ["invalid", "S014067362400123X"]}),
     [SD + "?download=true", SD], "R024"),
    (work("ieee", "https://ieeexplore.ieee.org/document/7654321",
          link=[{"content-type": "application/pdf", "URL": "https://ieeexplore.ieee.org/stamp/stamp.jsp?tp=&arnumber=7654321"}]),
     [IEEE], "R025"),
    (work("cell", "https://www.cell.com/cell/fulltext/S0092-8674(24)00123-4"),
     ["/https/www.cell.com/action/showPdf?pii=S0092-8674(24)00123-4"], "R023"),
    (work("AbC/Part2", "https://www.jstor.org/stable/10.1234/AbC/Part2"),
     ["/https/www.jstor.org/stable/pdfplus/10.1234/AbC/Part2.pdf"], "R022"),
    (work("reader", "https://www.ahajournals.org/doi/reader/10.1234/reader"),
     ["/https/www.ahajournals.org/doi/pdf/10.1234/reader"], "R032"),
    (work("iop", "https://iopscience.iop.org/article/10.1234/iop/meta"),
     ["/https/iopscience.iop.org/article/10.1234/iop/pdf"], "R029"),
    (work("conference", "https://epubs.siam.org/doi/10.1234/conference", type="proceedings-article",
          link=[{**LINK, "URL":"https://api.wiley.com/onlinelibrary/tdm/v1/articles/10.1234%2Fconference"},
                {**LINK, "URL":"https://api.elsevier.com/content/article/doi/10.1234%2Fconference"}]
          + [{"content-type": "application/pdf", "URL": "https://example.org/other"}] * 2
          + [{"content-type": "application/pdf", "URL": "https://example.org/current"}]),
     ["/https/example.org/other", "/https/example.org/current"], "API02"),
]


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        scoped = self.path.startswith("/https/api.crossref.org/")
        if self.headers.get("crossref-api-key") != ("Bearer synthetic" if scoped else None):
            self.server.bad_scope.append(self.path)
        if not self.server.measuring:
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        self.server.referers[self.path]=self.headers.get("Referer")
        if self.path in self.server.limits:
            return body_limits.reply(self)
        if self.path in self.server.replies:
            return body_response.reply(self)
        if self.path == ENTRY + "?download=true":
            self.send_response(302)
            self.send_header("Location", "https://" + ENTRY.removeprefix("/https/") + "?reader")
            self.end_headers()
            return
        if self.path == SD.replace("24", "25") + "?download=true":
            self.send_response(302)
            self.send_header("Location","https://" + SD.replace("24", "26").removeprefix("/https/"))
            self.end_headers()
            return
        if self.path.endswith("/handles/10.1234/cancel"):
            self.server.held.set()
            self.connection.settimeout(10)
            if self.connection.recv(1) == b"":
                self.server.closed.set()
            return
        if self.path.endswith("/handles/10.1234/moved"):
            data = json.dumps({"values":[{"type":"URL","data":{"value":
                "https://www.science.org/doi/10.1234/moved"}}]}).encode()
        elif self.path.endswith("/handles/10.1234/registered"):
            data = json.dumps({"values":[{"type":"URL","data":{"value":
                "https://linkinghub.elsevier.com/retrieve/pii/B014067362400123X"}}]}).encode()
        elif self.path.endswith("/handles/10.1234/query"):
            self.send_error(403)
            return
        elif self.path.startswith("/https/api.crossref.org/works/"):
            key = self.path.split("%2F")[-1]
            if key == "query":
                row = work(key, "https://www.sciencedirect.com/science/article",
                           **{"alternative-id":["invalid","B014067362400123X"]})
            else:
                row = work(key, "https://www.nature.com/articles/Dynamic", link=[
                    {**LINK, "URL":"https://repo.example/disallowed", "intended-application":"text-mining"},
                    {"URL":"https://repo.example/article.xml", "content-type":"application/xml"},
                    {**LINK, "URL":"https://example.org/doi/pdf/10.1234/another"},
                    {**LINK, "URL":"https://example.org/supplement.pdf"},
                    {**LINK, "URL":"https://repo.example/live?sig=temporary&b=2&a=1", "content-version":"am"}])
            data = json.dumps({"status":"ok","message-type":"work","message":row}).encode()
        elif self.path.startswith("/https/doi.org/api/handles/"):
            data = json.dumps({"values": [
                {"type": "HS_ADMIN", "data": {"value": "https://onlinelibrary.wiley.com"}},
                {"type": "URL", "data": {"value": "https://journals.sagepub.com/doi/10.1234/example"}}
            ]}).encode()
        elif self.path == PAUSE + "?download=true":
            data = b'<div class="PdfEmbed"><object data="?embed"></object></div>'
        elif self.path == EMBED:
            data = (b'<script type="application/json">{"url":"bogus.pdf","article":{"pdfDownload":'
                    b'{"urlMetadata":"../../Files/Body.PDF?md5=AbC&pid=Keep"}},"tail":"truncated')
        elif self.path == ENTRY + "?reader":
            data = b'<meta http-equiv="refresh" content="0; url=../../Files/Body.PDF?md5=AbC&amp;pid=Keep">'
        elif self.path in self.server.files:
            data = PDF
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
    env, command, query = loopback_cli(home, site.server_port, timeout=20)
    subprocess.run([*command, "config", "provider", "set", "crossref-key"],
                   input=b"synthetic\n", cwd=home, env=env, check=True, timeout=10)
    responses = list(body_response.cases(work))
    rows = [*(row for row, _, _ in responses), work("example"), work("cancel"), *(r for r, _, _ in DIRECT)]
    for key, host, path, rule in TEMPLATES:
        rows.append(work(key, f"https://{host}/article/10.1234/{key}",
                         type="proceedings-article" if rule == "R013" else "journal-article",
                         link=[{"URL": "https://repository.example/manuscript.pdf",
                                "content-type": "application/pdf", "content-version": "am"}]))
    rows.extend(body_limits.rows(work))
    session = query("search", "session", "create")["session_id"]
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": session, "AI4LD_SAMPLE_CROSSREF": json.dumps(rows)},
                   check=True, timeout=15)
    with desktop(home, env) as ui:
        papers = {}
        for candidate in query("search", "candidates", session, "--limit", str(len(rows))):
            selected = query("search", "select", session, candidate["candidate_id"])[0]
            if selected.get("completion_id"):
                query("completion", "wait", selected["completion_id"])
            paper = selected["paper_id"]
            detail = query("library", "show", paper, "--abstract")
            assert detail["bibliography"]["abstract_text"]
            papers[detail["title"]] = paper
        site.measuring = True
        body_limits.exercise(query, site, papers)
        site.paths.clear()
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
        for row, rule, route in responses:
            key = row["title"][0]
            site.paths.clear()
            site.replies.clear()
            for path, data in route:
                site.replies.setdefault(path, []).append(data)
            paper = papers[key]
            task = query("material", "wait", query("material", "body", paper)["acquisition_id"])
            print(key, task, site.paths)
            assert site.paths == [p for p, _ in route]
            assert task["fallback"] == (key in ("checkppr","midway","pii-conflict","ieee-conflict","stamp","loop","validation","roles","labels"))
            material = task["material"]
            assert material["version_evidence"]["rule"] == rule
            assert query("material", "list", paper)["items"] == [material]
            assert Path(material["path"]).read_bytes() == b"%PDF-reader"
            if key in ("midway", "checkppr", "pii-conflict", "ieee-conflict"):
                first, last = task["attempts"]
                assert first["failure"]["kind"] == "invalid_body" and first["status"] == 200
                assert not first["pdf_accepted"] and last["pdf_accepted"]
                assert material["source"] == "https://cdn.example.org"
            if key == "checkppr":
                assert task["attempts"][0]["rule"] == "R005"
                assert material["version"] == "am" and not material["version_evidence"]["version_of_record"]
                # No valid backup on replacement. Keep the original association and bytes.
                site.paths.clear()
                for path, data in route:
                    site.replies[path] = [data if isinstance(data, str) else b"%PDF-wrong"]
                site.replies[route[-1][0]] = ["https://journals.sagepub.com/doi/pdf/10.1234/other"]
                site.replies["/https/journals.sagepub.com/doi/pdf/10.1234/other"] = [b"%PDF-wrong"]
                receipt = query("material", "body", paper, "--replace", material["material_id"], material["original_id"])
                failed = query("material", "wait", receipt["acquisition_id"])
                print(key, failed, site.paths)
                assert site.paths[:4] == list(site.replies)
                assert failed["state"] == "failed" and all(not a["pdf_accepted"] for a in failed["attempts"])
                assert query("material", "list", paper)["items"] == [material]
                assert Path(material["path"]).read_bytes() == b"%PDF-reader"
            if key in ("linked-copy", "redirected-copy"):
                attempt, = task["attempts"]
                assert attempt["index"] == 0 and not attempt["version_of_record"]
                assert material["version_evidence"]["index"] == 1
                assert not material["version_evidence"]["version_of_record"]
                assert material["version"] == ("am" if key == "linked-copy" else None)
            if key in ("sage-reader", "sage-redirect"):
                attempt, = task["attempts"]
                assert attempt["rule"] == "R005" and not attempt["version_of_record"]
                assert material["version"] == "am" and not material["version_evidence"]["version_of_record"]
            if key in ("accepted", "uncertain"):
                assert not material["version_evidence"]["version_of_record"]
                assert material["version"] == ("am" if key == "accepted" else None)
            if key in ("intermediary", "reselect", "same-site", "redirects", "atypon"):
                published = key in ("redirects", "atypon")
                assert material["version_evidence"]["version_of_record"] == published
                assert material["version"] == ("publishedVersion" if published else None)
        site.replies.clear()
        for row, paths, rule in DIRECT:
            site.paths.clear()
            paper = papers[row["title"][0]]
            task = query("material", "wait", query("material", "body", paper)["acquisition_id"])
            print(rule, task, site.paths)
            assert paths == site.paths
            if row["title"] == ["paused"]:
                assert task["fallback"] and [a["pdf_accepted"] for a in task["attempts"]] == [True,False]
                assert task["attempts"][1]["status"] == 404
                assert task["material"]["version_evidence"]["index"] == 0
                assert site.referers[EMBED] == f"http://127.0.0.1:{site.server_port}{PAUSE}?download=true"
            if row["title"] == ["follow"]:
                assert not task["fallback"] and len(task["attempts"]) == 1
                assert site.referers[BODY] == f"http://127.0.0.1:{site.server_port}{ENTRY}?reader"
                assert "md5=AbC" not in json.dumps(task)
            if row["title"] == ["elsevier"]:
                evidence = task["material"]["version_evidence"]
                assert evidence["field"] == "alternative-id" and evidence["index"] == 1
                assert site.referers[SD] == f"http://127.0.0.1:{site.server_port}/https/www.sciencedirect.com/science/article"
            if row["title"] == ["registered"]:
                assert site.referers[REGISTERED] is None
            if row["title"] == ["foreign"]:
                assert len(task["attempts"]) == 2 and task["attempts"][0]["failure"]["kind"] == "invalid_body"
            assert task["fallback"] == (len(task["attempts"]) > 1)
            detail = query("library", "show", paper, "--abstract")
            if rule == "API02":
                assert "temporary" not in json.dumps([task, detail])
                if paths[-1] == SIGNED:
                    assert task["material"]["version"] == "am"
                    assert task["material"]["version_evidence"]["index"] == 4
            if paths[-1] == REGISTERED:
                assert "B014067362400123X" in json.dumps(detail)
                assert paths[0].endswith("broken") == task["fallback"]
            assert task["material"]["version_evidence"]["rule"] == rule
            assert Path(task["material"]["path"]).read_bytes() == PDF
        site.paths.clear()
        task = query("material", "body", papers["cancel"])["acquisition_id"]
        assert site.held.wait(5)
        query("material", "cancel", task)
        cancelled = query("material", "wait", task)
        assert cancelled["state"] == "cancelled" and not cancelled["attempts"]
        assert site.closed.wait(5) and site.paths == ["/https/doi.org/api/handles/10.1234/cancel"]
        assert not site.bad_scope, site.bad_scope
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    site.direct = {"/https/" + host + path for _, host, path, _ in TEMPLATES}
    site.measuring = site.replace = False
    site.files = {paths[-1] for _, paths, _ in DIRECT}
    site.files.add(SD.replace("24", "26"))
    site.bad_scope = []
    site.held = threading.Event()
    site.closed = threading.Event()
    site.limits = {}
    site.replies = {}
    site.referers = {}
    site.paths = []
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        exercise(Path(root) / "home", site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
