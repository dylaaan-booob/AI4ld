"""Native preprints and OpenAlex copies through the CLI and real CEF."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading

from browser import DESKTOP, CALLER, EVIDENCE, TEMP_ROOT, desktop
from session import offline_cli


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        reply = self.server.routes.get(self.path, 404)
        if isinstance(reply, int):
            self.send_error(reply)
            return
        self.send_response(302 if isinstance(reply, str) else 200)
        if isinstance(reply, str):
            self.send_header("Location", reply)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if isinstance(reply, bytes):
            self.wfile.write(reply)

    do_HEAD = do_GET


def exercise(home, site):
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{site.server_port}/unused",
               AI4LD_TEST_PDF_PORT=str(site.server_port))
    read, query = offline_cli(home, env)
    samples = []

    def observe(request, record):
        session = query("search", "session", "create")["session_id"]
        samples.append((session, request, record if isinstance(record, str) else json.dumps(record)))
        return session

    def select(session):
        candidate = query("search", "candidates", session)[0]["candidate_id"]
        selection = query("search", "select", session, candidate)[0]
        if selection.get("completion_id"):
            query("completion", "wait", selection["completion_id"])
        return selection["paper_id"]

    def download(paper, *args):
        task = query("material", "body", paper, *args)["acquisition_id"]
        result = query("material", "wait", task)
        print(result, site.paths)
        return result

    atom = (DESKTOP.parent / "crates/ai4ld-core/src/provider/samples/hirose.xml").read_text()
    atom = atom.replace("v1</id>", "v2</id>").replace(
        "<ax:comment>AISTATS 2026</ax:comment>", "<summary>Abstract</summary>")
    arxiv = observe(dict(kind="arxiv_exact", id=["2604.07191"]), atom)
    rxiv = {}
    for platform, doi in [("biorxiv", "10.1101/339747"), ("medrxiv", "10.1101/2020.09.09.20191205")]:
        rows = [dict(server=platform, doi=doi, version=str(i), category="cell biology",
                     authors="Doe, Jane", title=f"Revision {i}", abstract="Summary",
                     date=f"2021-01-0{i}", published="NA") for i in (1, 2)]
        rxiv[platform, doi] = observe(dict(kind="rxiv_exact", server=platform, doi=[doi]),
                                     dict(messages=[dict(status="ok", category="all")], collection=rows))
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": arxiv,
                        "AI4LD_SAMPLE_OBSERVATIONS": json.dumps(samples)}, check=True, timeout=15)
    with desktop(home, env) as ui:
        paper = select(arxiv)
        detail = query("library", "show", paper)
        assert detail["preprints"][0]["bibliography_revision"]["version"] == "v2"
        current = "/https/arxiv.org/pdf/2604.07191"
        site.routes = {current: "https://arxiv.org/pdf/2604.07191v3",
                       current + "v3": b"%PDF-v3"}
        result = download(paper)
        assert site.paths == [current, current + "v3"]
        body = result["material"]
        assert body["version"] == "v3"
        assert Path(body["path"]).read_bytes() == b"%PDF-v3"
        assert query("material", "list", paper)["items"] == [body]
        assert query("library", "show", paper) == detail
        for (platform, doi), session in rxiv.items():
            paper = select(session)
            site.paths.clear()
            url = f"https://www.{platform}.org/content/{doi}"
            current = "/https/" + url[8:]
            wrong = url + ("v4.full" if platform == "medrxiv" else "1v3.full.pdf")
            final = url.replace("www.", "") + ".full.pdf"
            site.routes = {current + ".full.pdf": wrong, "/https/" + wrong[8:]: b"%PDF-wrong",
                           current + "v2.full.pdf": final, "/https/" + final[8:]: b"%PDF-unnumbered"}
            done = download(paper)
            assert site.paths == list(site.routes)
            assert done["fallback"] and len(done["attempts"]) == 2
            assert done["attempts"][0]["failure"]["kind"] == "invalid_body"
            body = done["material"]
            assert body["version"] is None and not body["version_evidence"]["version_of_record"]
            assert Path(body["path"]).read_bytes() == b"%PDF-unnumbered"
            assert query("material", "list", paper)["items"] == [body]
            assert query("library", "show", paper)["title"] == "Revision 2"

        assert not ui.view()["tabs"]
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    server.paths = []
    server.routes = {}
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        exercise(Path(root) / "home", server)
    finally:
        server.shutdown()
print("PASS", EVIDENCE)
