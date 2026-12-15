"""Provider coordination and real CEF requests with outbound IP restricted to the fixture."""
import json
from pathlib import Path
import subprocess

from session import loopback_cli
from browser import DESKTOP, CALLER, desktop, wait_for
from body_fallback import run


def exercise(home, site):
    env, _, query = loopback_cli(home, site.server_port, timeout=25)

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
    pmc = observe(dict(kind="europe_pmc_exact", key=["PMC:PMC777"]),
                  dict(hitCount=1, resultList=dict(result=[dict(
                      source="PMC", id="PMC777", title="Another record",
                      journalTitle="Journal", abstractText="Abstract", pubTypeList=dict(pubType=["journal article"]))])))
    atom = (files / "hirose.xml").read_text().replace(
        "<ax:comment>AISTATS 2026</ax:comment>",
        "<summary>Abstract</summary><ax:doi>10.48550/arxiv.2604.07191</ax:doi>")
    arxiv = observe(dict(kind="arxiv_exact", id=["2604.07191"]), atom)
    doi = "10.1234/fallback"
    primary = dict(id="doi:" + doi, doi=doi, version="publishedVersion", source=dict(type="journal"))
    stable = dict(source=dict(type="repository"), pdf_url="https://repository.test/stable")
    best = dict(stable, pdf_url="https://repository.test/file?nonce=old")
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
    natives = {}
    for platform, doi in [("biorxiv", "10.1101/339747"), ("medrxiv", "10.1101/2020.09.09.20191205")]:
        row = dict(server=platform, doi=doi, version="2", category="cell biology",
                   authors="Doe, Jane", title="Revision two", abstract="Summary",
                   date="2021-01-02", published="NA")
        natives[platform, doi] = observe(dict(kind="rxiv_exact", server=platform, doi=[doi]),
                                        dict(messages=[dict(status="ok", category="all")], collection=[row]))
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": pubmed,
                        "AI4LD_SAMPLE_OBSERVATIONS": json.dumps(samples)}, check=True, timeout=15)
    with desktop(home, env) as ui:
        for (platform, doi), session in natives.items():
            paper = select(session)
            url = f"https://www.{platform}.org/content/{doi}"
            path = "/https/" + url[8:]
            api = f"/https/api.biorxiv.org/details/{platform}/{doi}/na/json"
            site.routes = {path + ".full.pdf": url + "v3.full.pdf", path + "v3.full.pdf": b"%PDF-v3", api: 403}
            done = download(paper)
            history = query("completion", "history", paper)
            refresh, = [r for r in history if "refresh" in r["mode"]]
            assert refresh["mode"]["refresh"][platform] == [doi]
            report = query("completion", "wait", refresh["completion_id"])
            print(report, site.paths)
            assert report["state"] == "failed" and site.paths == list(site.routes)
            assert query("library", "show", paper)["title"] == "Revision two"
            assert query("material", "list", paper)["items"] == [done["material"]]
            assert done["state"] == "succeeded" and done["material"]["version"] == "v3"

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
        assert "nonce=old" not in str(query("library", "show", paper))
        lookup = "/https/api.openalex.org/works/doi:10.1234%2Ffallback"
        refreshed = "/https/repository.test/file?nonce=new"
        fallback = "/https/repository.test/stable"
        updated = dict(source, best_oa_location=dict(best, pdf_url="https://repository.test/file?nonce=new"))
        site.routes = {lookup: json.dumps(updated).encode(), refreshed: b"%PDF-new", fallback: b"%PDF-stable"}
        done = download(paper)
        def p5():
            return [p for p in site.paths if p.startswith(("/https/api.openalex.org/works", "/https/repository.test/"))]
        assert p5() == [lookup, refreshed]
        assert "nonce=" not in str(done) + str(query("library", "show", paper))
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-new"
        site.paths.clear()
        site.routes[lookup] = 404
        old = done["material"]
        done = download(paper, "--replace", old["material_id"], old["original_id"])
        assert p5() == [lookup, fallback] and not done["fallback"]
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-stable"
        paper = select(pmc)
        assert query("library", "show", paper)["primary_identity"] == {"pmcid": "PMC777"}
        lookup = "/https/api.openalex.org/works/pmcid:PMC777"
        accepted = dict(version="acceptedVersion", source=dict(type="repository"),
                        pdf_url="https://repository.test/accepted.pdf")
        work = dict(id="W777", type="article", ids=dict(pmcid="PMC777"),
                    best_oa_location=accepted, locations=[])
        site.routes = {lookup: json.dumps(work).encode(), "/https/repository.test/accepted.pdf": b"%PDF-accepted"}
        done = download(paper)
        assert site.paths == ["/https/pmc.ncbi.nlm.nih.gov/articles/PMC777/", *site.routes]
        assert done["material"]["version"] == "acceptedVersion"
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-accepted"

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

        # Work identity is exact, but the same file can be disqualified by
        # another position even when the best location omits those fields.
        wrong_pmc = "https://pmc.ncbi.nlm.nih.gov/articles/PMC888/pdf/article.pdf"
        conflicts = [
            dict(best, version="submittedVersion"),
            dict(best, raw_type="supplementary-material"),
            dict(best, doi="10.1234/other", id="doi:10.1234/different"),
            dict(best, landing_page_url=wrong_pmc),
            dict(best, raw_type="preprint", pdf_url=best["pdf_url"].replace("repository.test", "REPOSITORY.TEST:443")),
        ]
        for wrong in [dict(work, ids={}), dict(work, ids=dict(pmid="234")),
                      dict(work, ids=dict(pmid="123", pmcid="PMC888")), dict(work, type="preprint"),
                      dict(work, primary_location=dict(source=dict(type="conference"))),
                      dict(work, best_oa_location=None, locations=[dict(best, raw_type="proceedings-article")]),
                      *(dict(work, locations=[conflict]) for conflict in conflicts)]:
            original = done["material"]
            site.paths.clear()
            site.routes[lookup] = json.dumps(wrong).encode()
            denied = download(paper, "--replace", original["material_id"], original["original_id"])
            assert site.paths == ["/https/pubmed.ncbi.nlm.nih.gov/123/", lookup] and not denied["attempts"]
            assert query("material", "list", paper)["items"] == [original]

        original = done["material"]
        site.paths.clear()
        wrong_pmlr = "https://proceedings.mlr.press/v10/other/other.pdf"
        wrong_ppr = "https://europepmc.org/articles/PPR123?pdf=render"
        redirects = {f"/https/repository.test/{i}": url
                     for i, url in enumerate([wrong_pmc, wrong_pmlr, wrong_ppr])}
        # Distinct addresses ensure a blacklist from the Work cannot hide a
        # missing identity check at the final redirect.
        locations = [dict(best, pdf_url=url + ("&" if "?" in url else "?") + "direct=1")
                     for url in redirects.values()]
        locations += [dict(best, pdf_url="https://" + p[7:]) for p in redirects]
        correct = "https://pmc.ncbi.nlm.nih.gov/articles/PMC567/pdf/article.pdf"
        locations.append(dict(best, pdf_url=correct))
        site.routes = {lookup: json.dumps(dict(work, best_oa_location=None, locations=locations)).encode()}
        for path, wrong in redirects.items():
            site.routes[path] = wrong
            site.routes["/https/" + wrong[8:]] = b"%PDF-wrong"
        site.routes["/https/" + correct[8:]] = b"%PDF-correct"
        done = download(paper, "--replace", original["material_id"], original["original_id"])
        assert site.paths == ["/https/pubmed.ncbi.nlm.nih.gov/123/", *site.routes]
        assert len(done["attempts"]) == 4 and done["fallback"]
        assert all(a["failure"]["kind"] == "invalid_body" for a in done["attempts"][:-1])
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-correct"
        assert query("material", "list", paper)["items"] == [done["material"]]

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
        latest = "/https/export.arxiv.org/api/query?id_list=2604.07191"
        site.routes[latest] = atom.replace("v1</id>", "v10</id>").encode()
        site.hold = latest
        try:
            done = download(paper)
            assert [a["rule"] for a in done["attempts"]] == ["PREPRINT", "OPENALEX", "OPENALEX"]
            body = done["material"]
            assert body["version"] == "v8" and Path(body["path"]).read_bytes() == b"%PDF-v8"
            assert site.received.wait(6) and site.paths == list(site.routes)
            assert query("library", "show", paper)["preprints"][0]["bibliography_revision"]["version"] == "v1"
            assert query("material", "body", paper, "--wait") == body
            history = query("completion", "history", paper)
            refresh, = [row for row in history if "refresh" in row["mode"]]
            assert refresh["mode"]["refresh"]["arxiv"] == ["2604.07191"]
            assert refresh["state"] == "running"
        finally:
            site.resume.set()
            site.hold = None
        report = query("completion", "wait", refresh["completion_id"])
        print(report)
        assert report["state"] == "completed" and len(report["attempts"]) == 1
        assert query("library", "show", paper)["preprints"][0]["bibliography_revision"]["version"] == "v10"
        assert query("material", "list", paper)["items"] == [body]

        for version in ("v10", "v9", ""):
            site.paths.clear()
            site.routes = {current: b"%PDF-other"} if not version else {
                current: "https://arxiv.org/pdf/2604.07191" + version, current + version: b"%PDF-other"}
            body = download(paper, "--replace", body["material_id"], body["original_id"])["material"]
            assert body["version"] == (version or None)
            assert len(query("completion", "history", paper)) == len(history)
            assert site.paths == list(site.routes)
        # Fail delivery only after the service owns the download. The isolated
        # parent stays private. Browser IPC uses its own endpoint.
        site.paths.clear()
        site.hold = current + "v11"
        site.routes = {current: "https://arxiv.org/pdf/2604.07191v11", site.hold: b"%PDF-v11"}
        site.received.clear()
        site.resume.clear()
        receipt = query("material", "body", paper, "--replace", body["material_id"], body["original_id"])
        endpoint = home / ".ai4ld/exec.sock"
        mode = endpoint.stat().st_mode & 0o777
        try:
            assert site.received.wait(8)
            endpoint.chmod(mode | 0o040)
            site.resume.set()
            done = query("material", "wait", receipt["acquisition_id"])
        finally:
            site.resume.set()
            site.hold = None
            if endpoint.exists():
                endpoint.chmod(mode)
        print("blocked delivery", done)
        assert site.paths == list(site.routes) and done["state"] == "succeeded"
        warning, = done["warnings"]
        blocked = query("completion", "status", warning["completion_id"])
        assert blocked["delivery"] == "blocked" and blocked["state"] == "failed"
        assert blocked["mode"]["refresh"]["arxiv"] == ["2604.07191"]
        assert query("material", "list", paper)["items"] == [done["material"]]
        assert Path(done["material"]["path"]).read_bytes() == b"%PDF-v11"
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


run(exercise)
