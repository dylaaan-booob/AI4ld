"""Native preprints and OpenAlex copies through the CLI and real CEF."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading

from browser import DESKTOP, CALLER, EVIDENCE, TEMP_ROOT, desktop, wait_for
from session import offline_cli


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/https/doi.org/10."):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            if self.path == "/https/doi.org/10.1234/article":
                self.server.blocked += 1
                self.wfile.write(b"<title>Sign in</title><form><input type=password></form>")
            else:
                self.wfile.write(b"<title>Article</title><main>Body</main>")
            return
        if self.path.endswith("/favicon.ico"):
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        if self.path == self.server.hold:
            self.server.received.set()
            assert self.server.resume.wait(20)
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
    same = observe(dict(kind="arxiv_exact", id=["2604.07191"]),
                   atom.replace("</entry>", '<category term="cs.LG"/></entry>'))
    newer = observe(dict(kind="arxiv_exact", id=["2604.07191"]), atom.replace("v2</id>", "v3</id>"))
    rxiv = {}
    for platform, doi in [("biorxiv", "10.1101/339747"), ("medrxiv", "10.1101/2020.09.09.20191205")]:
        rows = [dict(server=platform, doi=doi, version=str(i), category="cell biology",
                     authors="Doe, Jane", title=f"Revision {i}", abstract="Summary",
                     date=f"2021-01-0{i}", published="NA") for i in (1, 2)]
        rxiv[platform, doi] = observe(dict(kind="rxiv_exact", server=platform, doi=[doi]),
                                     dict(messages=[dict(status="ok", category="all")], collection=rows))
    doi = "10.1234/article"
    primary = dict(id="doi:" + doi, doi=doi, source=dict(type="journal"), version="publishedVersion")
    copy = dict(source=dict(type="repository"))
    best = dict(copy, version="publishedVersion", pdf_url="https://copies.test/best")
    locations = [primary, dict(copy, version="acceptedVersion", pdf_url="https://copies.test/accepted"),
                 best, dict(copy, pdf_url="https://copies.test/later")]
    work = dict(id="https://openalex.org/W23", type="article", title="Article", doi=doi,
                authorships=[dict(author=dict(display_name="Ada"))], is_authors_truncated=False,
                abstract_inverted_index={"Example": [0]}, primary_location=primary, best_oa_location=best,
                locations_count=len(locations), locations=locations)
    article = observe(dict(kind="openalex_exact", work_id=["W23"], doi=[]),
                      dict(meta=dict(count=1), results=[work]))
    xml = (DESKTOP.parent / "crates/ai4ld-core/src/provider/samples/pubmed.xml").read_text()
    medical = observe(dict(kind="pubmed_exact", pmid=["123"], doi=[]),
                      xml.replace("10.1234/Example", doi))
    journal = "10.1109/mcse.2011.37"
    published = dict(primary, id="doi:" + journal, doi=journal)
    draft = dict(id="pmh:oai:arXiv.org:1102.1523", doi="10.48550/arxiv.1102.1523",
                 version="submittedVersion", source=dict(type="repository", display_name="arXiv"),
                 landing_page_url="http://arxiv.org/abs/1102.1523", pdf_url="https://arxiv.org/pdf/1102.1523")
    variants = [published, draft, dict(copy, raw_type="preprint", pdf_url="https://copies.test/draft"),
                dict(copy, landing_page_url="https://arxiv.org/abs/1102.1523", pdf_url="https://copies.test/deposit"),
                dict(source=dict(type="conference"), doi=journal, pdf_url="https://copies.test/conference"),
                dict(copy, doi=journal, pdf_url="https://copies.test/supplement.pdf"),
                dict(copy, doi="10.5555/other", version="publishedVersion", pdf_url="https://copies.test/other"),
                dict(copy, pdf_url="https://copies.test/ambiguous"),
                dict(copy, doi=journal, version="acceptedVersion", pdf_url="https://copies.test/target")]
    numpy = observe(dict(kind="openalex_exact", work_id=["W2146292423"], doi=[]),
                    dict(meta=dict(count=1), results=[dict(work, id="W2146292423", title="The NumPy Array",
                         doi=journal, primary_location=published, locations_count=len(variants)+1,
                         locations=variants, best_oa_location=dict(copy, doi="invalid", pdf_url="https://copies.test/bad"))]))
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": arxiv,
                        "AI4LD_SAMPLE_OBSERVATIONS": json.dumps(samples)}, check=True, timeout=15)
    with desktop(home, env) as ui:
        paper = select(numpy)
        site.paths.clear()
        site.routes = {"/https/copies.test/target": b"%PDF-target"}
        done = download(paper)
        assert site.paths == list(site.routes)
        assert done["material"]["version"] == "acceptedVersion"
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-target"
        paper = select(article)
        site.paths.clear()
        site.blocked = 0
        best_path = "/https/copies.test/best"
        accepted = "/https/copies.test/accepted"
        site.routes = {best_path: b"%PDF-unknown", accepted: b"%PDF-accepted"}
        done = download(paper)
        assert site.blocked == 1 and site.paths == [best_path]
        old = done["material"]
        assert old["version"] is None and not old["version_evidence"]["version_of_record"]
        assert old["version_evidence"]["field"] == "best_oa_location.pdf_url"
        site.paths.clear()
        site.routes[best_path] = 403
        done = download(paper, "--replace", old["material_id"], old["original_id"])
        assert site.paths == [best_path, accepted]
        assert done["fallback"] and [a["status"] for a in done["attempts"]] == [403, 200]
        copy = done["material"]
        assert copy["version"] == "acceptedVersion" and copy["version_evidence"]["index"] == 1
        assert copy["version_evidence"]["provider"] == "openalex"
        assert Path(copy["path"]).read_bytes() == b"%PDF-accepted"
        assert query("material", "list", paper)["items"] == [copy]

        # A second selection supplies the same DOI's PMID after dispatch.
        site.paths.clear()
        wrong = "https://europepmc.org/article/MED/999"
        site.routes[best_path] = wrong
        site.routes["/https/europepmc.org/article/MED/999"] = b"%PDF-wrong"
        site.hold = best_path
        task = query("material", "body", paper, "--replace", copy["material_id"], copy["original_id"])
        try:
            assert site.received.wait(8)
            assert select(medical) == paper
            assert {"pmid": "123"} in query("library", "show", paper)["direct_identifiers"]
        finally:
            site.hold = None
            site.resume.set()
        done = query("material", "wait", task["acquisition_id"])
        print("concurrent PubMed evidence", done, site.paths)
        assert site.paths == [best_path, "/https/europepmc.org/article/MED/999", accepted]
        assert done["fallback"] and done["attempts"][0]["failure"]["kind"] == "invalid_body"
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-accepted"
        assert query("material", "list", paper)["items"] == [done["material"]]
        site.paths.clear()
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

        for session in (same, newer):
            site.paths.clear()
            site.hold = current + "v3"
            site.received.clear()
            site.resume.clear()
            before = query("completion", "history", paper)
            task = query("material", "body", paper, "--replace", body["material_id"], body["original_id"])
            try:
                assert site.received.wait(8)
                assert select(session) == paper
                (home / "base").write_text(json.dumps(query("library", "note", "read", paper, "--base")))
                (home / "note").write_text(session)
                query("library", "note", "save", paper, "--base", "base", "--proposed", "note")
            finally:
                site.hold = None
                site.resume.set()
            done = query("material", "wait", task["acquisition_id"])
            print(done)
            assert site.paths == [current, current + "v3"] and done["attempts"][0]["pdf_accepted"]
            if session == newer:
                assert done["error"]["kind"] == "material_association_failed"
                assert [r["completion_id"] for r in query("completion", "history", paper) if "refresh" in r["mode"]] == [
                    r["completion_id"] for r in before if "refresh" in r["mode"]]
                assert query("library", "show", paper)["preprints"][0]["bibliography_revision"]["version"] == "v3"
            else:
                assert done["state"] == "succeeded"
                body = done["material"]
            assert query("material", "list", paper)["items"] == [body]
            assert Path(body["path"]).read_bytes() == b"%PDF-v3"
            assert read("library", "note", "read", paper) == session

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

            # Allfold test_native_rxiv_landing_falls_back_to_the_current_pdf_without_service.
            site.paths.clear()
            html = (f'<meta name="citation_pdf_url" content="{url}1v4.full.pdf">'
                    f'<meta name="citation_pdf_url" content="{url}v4.full.pdf">')
            site.routes = {current + ".full.pdf": url, current: html.encode(),
                           current + "v4.full.pdf": b"%PDF-current"}
            done = download(paper, "--replace", body["material_id"], body["original_id"])
            assert site.paths == list(site.routes) and not done["fallback"]
            assert done["material"]["version"] == "v4"
            assert Path(done["material"]["path"]).read_bytes() == b"%PDF-current"
            assert query("material", "list", paper)["items"] == [done["material"]]

        assert not ui.view()["tabs"]
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


def run(exercise):
    with ThreadingHTTPServer(("127.0.0.1", 0), Site) as server, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
        server.paths = []
        server.blocked = 0
        server.routes = {}
        server.hold = None
        server.received = threading.Event()
        server.resume = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            (Path(root) / "home").mkdir()
            exercise(Path(root) / "home", server)
        finally:
            server.shutdown()
    print("PASS", EVIDENCE)


if __name__ == "__main__":
    run(exercise)
