"""Provider coordination and real CEF requests with outbound IP restricted to the fixture."""
import json
from pathlib import Path
import subprocess

from browser import DESKTOP, CALLER, desktop, wait_for
from body_fallback import run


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
            ["/usr/bin/sandbox-exec", "-p", profile, cli, *args], cwd=home, env=env, timeout=25))

    def observe(request, record):
        session = query("search", "session", "create")["session_id"]
        samples.append((session, request, record if isinstance(record, str) else json.dumps(record)))
        return session

    def select(session):
        candidate = query("search", "candidates", session)[0]["candidate_id"]
        selection = query("search", "select", session, candidate)[0]
        if selection.get("completion_id"):
            query("completion", "wait", selection["completion_id"])
        site.paths.clear()
        return selection["paper_id"]

    def download(paper, *args):
        task = query("material", "body", paper, *args)["acquisition_id"]
        result = query("material", "wait", task)
        print(result, site.paths)
        return result

    samples = []
    files = DESKTOP.parent / "crates/ai4ld-core/src/provider/samples"
    xml = "\n".join(line for line in (files / "pubmed.xml").read_text().splitlines() if "ELocationID" not in line)
    pubmed = observe(dict(kind="pubmed_exact", pmid=["123"], doi=[]), xml)
    atom = (files / "hirose.xml").read_text().replace(
        "<ax:comment>AISTATS 2026</ax:comment>",
        "<summary>Abstract</summary><ax:doi>10.48550/arxiv.2604.07191</ax:doi>")
    arxiv = observe(dict(kind="arxiv_exact", id=["2604.07191"]), atom)
    doi = "10.1234/fallback"
    primary = dict(id="doi:" + doi, doi=doi, version="publishedVersion", source=dict(type="journal"))
    stable = dict(source=dict(type="repository"), pdf_url="https://repository.test/stable")
    best = dict(stable, pdf_url="https://repository.test/file?signature=old")
    source = dict(id="W989", type="article", title="A record", doi=doi,
                  authorships=[dict(author=dict(display_name="Ada"))], is_authors_truncated=False,
                  abstract_inverted_index={"Example": [0]}, primary_location=primary,
                  locations=[primary, stable], locations_count=2, best_oa_location=best)
    stored = observe(dict(kind="openalex_exact", work_id=["W989"], doi=[]),
                     dict(meta=dict(count=1), results=[source]))
    pre = "10.1101/2024.03.02.123456"
    preprint = dict(id="doi:" + pre, doi=pre, version="submittedVersion", pdf_url=None,
                    source=dict(type="repository", display_name="bioRxiv"))
    rxiv = observe(dict(kind="openalex_exact", work_id=["W912"], doi=[]),
                   dict(meta=dict(count=1), results=[dict(source, id="W912", type="preprint", doi=pre,
                        primary_location=preprint, locations=[preprint], locations_count=1, best_oa_location=None)]))
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": pubmed,
                        "AI4LD_SAMPLE_OBSERVATIONS": json.dumps(samples)}, check=True, timeout=15)
    with desktop(home, env) as ui:
        paper = select(rxiv)
        current = "/https/www.biorxiv.org/content/" + pre + ".full.pdf"
        site.routes = {current: b"%PDF-native"}
        done = download(paper)
        assert site.paths == [current]
        assert done["material"]["version"] is None
        primary_id = query("library", "show", paper)["primary_identity"]
        assert primary_id == {"doi": pre}
        site.routes[current] = 403
        site.paths.clear()
        original = done["material"]
        denied = download(paper, "--replace", original["material_id"], original["original_id"])
        assert site.paths == [current] and denied["state"] == "failed"
        assert query("material", "list", paper)["items"] == [original]

        paper = select(stored)
        assert "signature=old" not in str(query("library", "show", paper))
        lookup = "/https/api.openalex.org/works/doi:10.1234%2Ffallback"
        refreshed = "/https/repository.test/file?signature=new"
        fallback = "/https/repository.test/stable"
        updated = dict(source, best_oa_location=dict(best, pdf_url="https://repository.test/file?signature=new"))
        site.routes = {lookup: json.dumps(updated).encode(), refreshed: b"%PDF-new", fallback: b"%PDF-stable"}
        done = download(paper)
        def p5():
            return [p for p in site.paths if p.startswith(("/https/api.openalex.org/works", "/https/repository.test/"))]
        assert p5() == [lookup, refreshed]
        assert "signature=" not in str(done) + str(query("library", "show", paper))
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-new"
        site.paths.clear()
        site.routes[lookup] = 404
        old = done["material"]
        done = download(paper, "--replace", old["material_id"], old["original_id"])
        assert p5() == [lookup, fallback] and not done["fallback"]
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-stable"
        paper = select(pubmed)
        assert query("library", "show", paper)["primary_identity"] == {"pmid": "123"}
        lookup = "/https/api.openalex.org/works/pmid:123"
        copy = "/https/repository.test/file?signature=transient-value"
        best = dict(version="acceptedVersion", source=dict(type="repository"),
                    pdf_url="https://repository.test/file?signature=transient-value")
        work = dict(id="W889", type="article", ids=dict(pmid="https://pubmed.ncbi.nlm.nih.gov/123"),
                    best_oa_location=best, locations=[best])
        site.routes = {lookup: json.dumps(work).encode(), copy: b"%PDF-accepted"}
        done = download(paper)
        assert site.paths == ["/https/pubmed.ncbi.nlm.nih.gov/123/", lookup, copy]
        assert done["material"]["version"] == "acceptedVersion"
        assert done["attempts"][0]["target"] == {"pmid": "123"}
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-accepted"
        assert "transient-value" not in str(done) + str(query("library", "show", paper))

        for wrong in [dict(work, ids={}), dict(work, ids=dict(pmid="234")),
                      dict(work, ids=dict(pmid="123", pmcid="PMC888")), dict(work, type="preprint"),
                      dict(work, primary_location=dict(source=dict(type="conference"))),
                      dict(work, best_oa_location=None, locations=[dict(best, raw_type="proceedings-article")])]:
            original = done["material"]
            site.paths.clear()
            site.routes[lookup] = json.dumps(wrong).encode()
            denied = download(paper, "--replace", original["material_id"], original["original_id"])
            assert site.paths == ["/https/pubmed.ncbi.nlm.nih.gov/123/", lookup] and not denied["attempts"]
            assert query("material", "list", paper)["items"] == [original]

        paper = select(arxiv)
        current = "/https/arxiv.org/pdf/2604.07191"
        lookup = "/https/api.openalex.org/works/doi:10.48550%2Farxiv.2604.07191"
        urls = ["https://arxiv.org/pdf/2604.07191", "https://arxiv.org/pdf/2604.09999",
                "https://copy.test/file", "https://arxiv.org/pdf/2604.07191v9",
                "https://arxiv.org/pdf/2604.07191v9", "https://arxiv.org/pdf/2604.07191v8"]
        work = dict(id="W666", type="preprint", doi="10.48550/arxiv.2604.07191",
                    locations=[dict(pdf_url=url, version="submittedVersion") for url in urls],
                    best_oa_location=dict(pdf_url="https://arxiv.org/abs/2604.07191"))
        other = "https://arxiv.org/pdf/2412.12345"
        site.routes = {current: 404, lookup: json.dumps(work).encode(), current+"v9": other,
                       "/https/"+other[8:]: b"%PDF-wrong", current+"v8": b"%PDF-v8"}
        done = download(paper)
        assert site.paths == list(site.routes)
        assert [a["rule"] for a in done["attempts"]] == ["PREPRINT", "OPENALEX", "OPENALEX"]
        assert done["material"]["version"] == "v8"
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-v8"
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


run(exercise)
