"""WoS searches through the execution service and a hidden real CEF host."""
from http.server import ThreadingHTTPServer
import portal
from pathlib import Path
from urllib.parse import parse_qs, urlsplit
import html
import json
import signal
import select
import subprocess
import tempfile
import threading
import time

from browser import BACKGROUND, paint_signal, wait_for_button, EVIDENCE, TEMP_ROOT, access_cli, desktop, probe, wait_for, window_id

ZERO = '<app-advanced-search-form><div class="search-error" role="alert"><b>Your search found no results.</b></div></app-advanced-search-form>'
ADVANCED = "/wos/woscc/advanced-search"
SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(portal.Site):
    product = "Web of Science"

    def do_GET(self):
        url = urlsplit(self.path)
        site = self.server
        if self.path == portal.PRESELECT or url.path == "/wxds" or url.path.startswith("/resource/"):
            return super().do_GET()
        site.paths.append(self.path)
        if url.path == ADVANCED and BACKGROUND and site.paths.count(ADVANCED) == 1 and not site.queries:
            self.send_response(503)
            self.send_header("cf-mitigated", "challenge")
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<main>Core Collection</main><textarea id="advancedSearchInputArea"></textarea>
              <button data-ta="run-search" onclick="fetch('/premature-query')">Search</button>
              <script>setTimeout(() => location.reload(), 700)</script>""")
            return
        if url.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/file?" + url.query)
            self.end_headers()
            return
        if url.path == "/file":
            assert not url.fragment
            request = parse_qs(url.query)
            site.files.append(request)
            print("native file request", request)
            text = "FN Clarivate Analytics Web of Science\nVR 1.0\n"
            for i in range(int(request["first"][0]), int(request["last"][0]) + 1):
                if site.case == "lost":
                    text += "PT J\nTI After loss\nUT WOS:1001\nPM 1510001\nSN 0028-0836\nER\n"
                    continue
                if site.case == "article":
                    text += "PT J\nTI Article\nUT WOS:1530\nSN 0028-0836\nDI 10.1234/recovery\nER\n"
                    continue
                if site.case == "pmids":
                    text += f"PT J\nTI PMID {i}\nUT WOS:7777\nPM 7788{i}\nSN 0028-0836\nER\n"
                    continue
                if site.case == "groups":
                    row = ["", "UT WOS:1001\nAB New summary", "UT WOS:1510\nDI 10.1234/a", "UT WOS:1511",
                           "UT WOS:1510\nDI 10.1234/b", "UT WOS:1511", "TI No key"][i]
                    text += f"PT J\nTI Group {i}\n{row}\nSN 0028-0836\nER\n"
                    continue
                text += f"PT J\nTI Record {i}\nUT WOS:100{i}\nSN 0028-0836\nER\n"
            if site.case == "groups" and request["first"] == ["4"]:
                site.holding.set()
                assert site.release.wait(20)
            data = (text + "EF\n").encode()
            if site.case == "broken" or (site.case=="corrupt" and request["first"]==["2"]):
                data = text.encode()
            if site.slow:
                data += b" " * 262144
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Disposition", 'attachment; filename="savedrecs.txt"')
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            if site.slow:
                self.wfile.write(data[:-4])
                self.connection.settimeout(12)
                try:
                    if self.connection.recv(1) == b"":
                        site.stopped.set()
                except ConnectionResetError:
                    site.stopped.set()
            else:
                self.wfile.write(data)
            return
        page = ""
        if url.path == "/articles":
            self.send_response(302)
            self.send_header("Location", "/wos/woscc/smart-search")
        else:
            self.send_response(200)
            if url.path == "/confirm":
                page = """<title>Verification</title><h1>Web of Science</h1>
                    <p>Confirm access to the next export</p>""" + paint_signal().decode()
            if url.path == "/approval":
                site.blocked.set()
                if site.release.wait(15):
                    page=site.action
            if url.path == "/article":
                page = """<title>Journal</title><meta name="citation_doi" content="10.1234/recovery">
                <meta name="citation_pdf_url" content="https://journal.example/body.pdf">
                <meta name="citation_abstract" content="Article after selection">
                <meta name="citation_online_date" content="2024/02/29"><article>Record</article>"""
            if url.path == "/wos/woscc/smart-search":
                # A successful main document can precede the rendered search view.
                page = """<title>Smart Search</title><body><script>setTimeout(() => {
                  document.body.innerHTML = '<main>Web of Science Core Collection <input placeholder="Search documents"><a href="/wos/alldb/basic-search">Advanced Search</a></main>';
                  fetch('/rendered');
                }, 500)</script></body>"""
                if site.case == "landing-error":
                    page = "<h1>An error has occurred with this Institutional Sign In request.</h1>"
                elif site.case == "landing-empty":
                    page = "<title>Smart Search</title><body><script></script></body>"
                elif site.case == "landing-shell":
                    page = "<title>Smart Search</title><app-root></app-root>"
                elif site.case == "landing-challenge":
                    page = """<main>Loading...</main><script>setTimeout(() => {
                      document.body.innerHTML = '<div class="h-captcha">Verification required</div>';
                    }, 350)</script>"""
            if url.path == ADVANCED:
                page = """<main>Core Collection</main><textarea id="advancedSearchInputArea"></textarea>
                  <button data-ta="run-search" onclick="run()">Search</button>
                  <script>async function run(){
                    const reply = await fetch('/submit?q='+encodeURIComponent(advancedSearchInputArea.value));
                    const mode = await reply.text();
                    if(mode==='zero')document.body.insertAdjacentHTML("beforeend", '__ZERO__');
                    if(mode==='auth')document.body.innerHTML='<div role="alert">Verification required</div>';
                    if(mode==='auth-other-db'){
                      document.body.innerHTML='<div role="alert">Verification required</div>';
                      await fetch('/approval');
                      location.href='/wos/alldb/summary/set-17/relevance/1';
                    }
                    if(mode==='server')document.body.innerHTML='<div>Server.unexpectedError</div>';
                    if(mode==='no-sort')location.href='/wos/woscc/summary/set-17';
                    if(mode==='hits')location.href='/wos/woscc/summary/set-17/relevance/1';
                  }</script>""".replace("__ZERO__", ZERO)
                if site.query_mode == "failed-click":
                    page += """<script>document.querySelector("button").click = () => {
                        location.href = "/wos/woscc/summary/set-17/relevance/1";
                        throw new Error("submission failed");
                    };</script>"""
                if site.query_mode == "stale":
                    page += ZERO
            if url.path == "/submit":
                site.queries.append(parse_qs(url.query)["q"][0])
                if site.case == "late-results":
                    # Return after the caller starts observing the submitted editor.
                    time.sleep(0.2)
                page = "hits" if site.query_mode == "stale" else site.query_mode
            if url.path.startswith(("/wos/woscc/summary/", "/wos/alldb/summary/")):
                page = Path(__file__).with_name("wos-export.html").read_text().replace("__CASE__", site.case)
                page = page.replace("__NATIVE__", html.escape(site.queries[-1]))
                if not BACKGROUND:
                    page += paint_signal(button=True).decode()
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(page.encode())


def visit(home, site):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_ARTICLE_PORT=str(site.server_port),
               AI4LD_TEST_CARSI_TARGETS="webofscience.com",
               AI4LD_TEST_URL=f"http://127.0.0.1:{site.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    trace = home / "trace.log"
    trace.touch(mode=0o600)
    command, access = access_cli(home, env)
    # The CLI's execution service may schedule metadata completion after selection.
    # Only the separate CEF host needs IP access to our HTTP fixture.
    cli = ["/usr/bin/sandbox-exec", "-p",
           '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))',
           command[0].with_name("ai4ld-loopback")]

    def check_export(start, terminal, *expected):
        lines = [row.split() for row in trace.read_text()[start:].splitlines()]
        owner, = [row for row in lines if row[3] == "service.acquired"]
        page, task = owner[2], owner[4]
        stages = {row[3] for row in lines if row[2] == page}
        assert set(expected) <= stages, (expected, stages)
        assert any(row[3:] == [terminal, task] for row in lines), lines

    def entries_after_cancel(queries, expected):
        # Cancellation closes a busy service page but can retain an idle one.
        # Verify this search before predicting whether the next needs the portal.
        wait_for(lambda: not (access("status", sid)["page"] or {}).get("occupied"))
        page = access("status", sid)["page"]
        entries = site.paths.count(portal.PRESELECT)
        print("portal after cancel", len(site.queries), entries, "retained", page is not None)
        assert (len(site.queries), entries) == (queries, expected)
        return expected + int(page is None)

    def search(*args, failure=False):
        return invoke("search", *args, failure=failure)

    def invoke(*args, failure=False):
        result = subprocess.run([*cli, *args], cwd=home, env=env,
                                capture_output=True, text=True, timeout=25)
        print(*args, result.returncode, result.stdout, result.stderr)
        assert result.returncode == int(failure)
        return json.loads(result.stderr.splitlines()[-1] if failure else result.stdout)

    access("institution", SCHOOL)
    sid = access("add", "--carsi", "Web of Science")["services"][0]["id"]
    session = search("session", "create")["session_id"]
    args = ["keyword", session, "--provider", "wos", "--search", "TS=(cat* NEAR/2 dog) OR TI=(fish)",
            "--from", "2024-02-29", "--to", "2024-03-01", "--issn", "14764687", "00280836"]
    if not BACKGROUND:
        env["AI4LD_TEST_WOS_PRESENT_FAILURE"]="1"
        site.case, site.action = "challenge", "continue"
        site.release, site.blocked = threading.Event(), threading.Event()
        with desktop(home, env) as ui:
            active=search(*args, "--background")["search_id"]
            def pending():
                return search("status",active)["wos"].get("intervention")
            try:
                assert site.blocked.wait(8)
                wait_for(pending)
                request=pending()
                page=request["page"]["id"]
                search("present",active,request["id"],request["revision"],failure=True)
                wait_for(lambda: "无法呈现" in pending()["feedback"])
                search("present",active,request["id"],pending()["revision"])
                wait_for(lambda: pending()["presented"])
                search("review",active,request["id"],pending()["revision"])
                wait_for(lambda: "未通过" in pending()["feedback"])
                wait_for_button(ui,site,page,"/wos/woscc/summary/set-17/relevance/1")
                ui.screenshot("wos-intervention")
                ui.step(f"article {page}")
                wait_for(lambda: "/painted/confirm" in site.paths)
                ui.screenshot("wos-popup")
            finally:
                site.release.set()
            assert search("wait",active)["confirmed"]==2
            assert len(site.queries)==1 and len(site.files)==2
            ui.step("exit")
            assert ui.app.wait(timeout=10)==0
            wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        return
    with desktop(home, env) as ui, subprocess.Popen([probe("focus")], stdout=subprocess.PIPE, text=True) as monitor:
        initial_front = ""
        try:
            initial_front = monitor.stdout.readline().strip()
            assert initial_front.startswith("front ")
            for site.case, message in [("landing-empty", "无法确认目标页面内容"),
                                       ("landing-error", "机构登录请求出错")]:
                failure = access("prepare", sid, "--timeout", "8")["latest"]
                assert failure["outcome"] == "Failed" and message in failure["error"], failure
                assert failure["access"][0] == {"stage":"entry", "route":"portal", "reason":"wos"}
            site.case = "landing-challenge"
            request = access("prepare", sid, "--background")["latest"]["id"]
            wait_for(lambda: access("progress", request)["latest"].get("interventions"))
            access("cancel", request)
            assert access("wait", request)["latest"]["outcome"] == "Cancelled"
            assert not site.queries and not site.files
            site.case = ""
            site.paths.clear()
            result = search(*args)
            assert site.paths.count(portal.PRESELECT) == site.paths.count(portal.DETAIL) == 1
            assert site.paths.count("/click/17") == 1 and not any(p.startswith("/?") for p in site.paths)
            assert site.paths.index("/rendered") < site.paths.index(ADVANCED)
            assert site.paths.count(ADVANCED) == 2 and "/premature-query" not in site.paths
            assert not any(p.startswith("/wos/alldb/") for p in site.paths)
            assert site.queries == ["(TS=(cat* NEAR/2 dog) OR TI=(fish)) AND IS=(0028-0836 OR 1476-4687) AND DOP=2024-02-29/2024-03-01"]
            assert result["state"] == "completed" and result["retrieved"] == 2
            assert result["wos"]["total"] == 2
            assert result["wos"]["sort"] == "relevance"
            assert site.files == [dict(first=["1"], last=["2"], range=["true"], saves=["2"],
                fields=["authorTitleSource_AUTHORS,authorTitleSource_TITLE,authorTitleSource_SOURCE,"
                        "authorTitleSource_ISSN,authorTitleSource_PMID,abstractKeywordAddress_ABSTRACT,"
                        "abstractKeywordAddress_DOCTYPE,abstractKeywordAddress_KEYWORDS"])]
            rows = search("results", result["search_id"])
            assert [r["title"] for r in rows] == ["Record 1", "Record 2"]
            assert search("show", result["search_id"])["wos"] == result["wos"]
            assert search("result", rows[1]["result_id"])["evidence"]["discovery"]["wos"]["position"] == 2
            candidate = rows[0]["candidate_id"]
            search("exclude", session, candidate)
            assert search("candidate", candidate)["decision"] == "excluded"
            selected = search("select", session, candidate)[0]
            assert selected["paper_id"] and search("candidate", candidate)["decision"] == "selected"
            site.query_mode = "stale"
            stale = search(*args, failure=True)
            assert search("show", stale["search_id"])["first_problem"] == "wos_stale_results"
            assert len(site.queries) == 1
            site.query_mode = "zero"
            zero = search(*args)
            assert zero["state"] == "completed" and zero["wos"]["total"] == 0
            assert len(site.queries) == 2
            assert site.paths.count(portal.PRESELECT) == 1
            site.query_mode = "pending"
            ongoing = search(*args, "--background")["search_id"]
            wait_for(lambda: len(site.queries) == 3)
            assert access("status", sid)["page"]["occupied"]
            assert search("status", ongoing)["state"] == "running"
            other = search(*args, failure=True)
            assert search("show", other["search_id"])["first_problem"] == "wos_page_busy"
            assert access("prepare", sid)["latest"]["outcome"] == "Failed"
            assert search("cancel", ongoing)["accepted"]
            assert search("wait", ongoing)["state"] == "cancelled"
            expected_entries = entries_after_cancel(3, 1)
            site.query_mode = "auth"
            with subprocess.Popen([*cli, "search", *args], cwd=home, env=env, text=True,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as sync:
                try:
                    assert select.select([sync.stderr], [], [], 8)[0]
                    notice = json.loads(sync.stderr.readline())
                    assert notice["code"] == "intervention_required", notice
                    active = notice["search_id"]
                    pending = search("status", active)["wos"]["intervention"]
                    assert pending["id"] == notice["request_id"] and not pending["presented"]
                    with subprocess.Popen([*cli, "search", "wait", active], cwd=home, env=env,
                                           text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as waiter:
                        try:
                            assert select.select([waiter.stderr], [], [], 8)[0]
                            assert json.loads(waiter.stderr.readline())["request_id"] == pending["id"]
                            waiter.send_signal(signal.SIGINT)
                            assert waiter.wait(timeout=5) != 0
                            assert search("status", active)["state"] == "running"
                        finally:
                            if waiter.poll() is None:
                                waiter.kill()
                    sync.send_signal(signal.SIGINT)
                    assert sync.wait(timeout=10) != 0
                    assert search("wait", active)["state"] == "cancelled"
                    search("present", active, pending["id"], pending["revision"], failure=True)
                finally:
                    if sync.poll() is None:
                        sync.kill()
            expected_entries = entries_after_cancel(4, expected_entries)
            for mode, issue in [("server", "wos_service_error")]:
                site.query_mode = mode
                sid_query = search(*args, "--background")["search_id"]
                wait_for(lambda: search("status", sid_query)["state"] != "running")
                settled = search("wait", sid_query)
                assert settled["first_problem"] == issue and settled["wos"]["total"] is None
            assert len(search("history", session)) == 7
            entries = site.paths.count(portal.PRESELECT)
            print("portal total", len(site.queries), entries, "expected", expected_entries)
            assert (len(site.queries), entries) == (5, expected_entries)
            site.case = "landing-shell"
            shell = access("prepare", sid, "--timeout", "8")
            assert shell["latest"]["outcome"] == "Opened", shell
            site.case = ""
            site.query_mode, site.action = "auth-other-db", "continue"
            site.release, site.blocked = threading.Event(), threading.Event()
            active = search(*args, "--background")["search_id"]
            try:
                assert site.blocked.wait(8)
                wait_for(lambda: search("status", active)["wos"].get("intervention"))
            finally:
                site.release.set()
            assert search("wait", active)["first_problem"] == "wos_result_unconfirmed"
            site.query_mode = "failed-click"
            submitted = len(site.queries)
            failed = search(*args, failure=True)["search_id"]
            assert search("show", failed)["first_problem"] == "wos_result_unconfirmed"
            assert len(site.queries) == submitted and len(site.files) == 1
            site.query_mode = "hits"
            for site.case in ("rebuilt", "blob", "redirect", "async-url"):
                print("export", site.case)
                before = len(site.files)
                start = trace.stat().st_size
                limited = search(*args, "--limit", "1")
                check_export(start, "task.finished", "query.confirmed", "download.request",
                             "download.completed", "file.received", "service.released")
                assert limited["limited"] and limited["retrieved"] == 1
                assert len(site.files) == before + 1 and site.files[-1]["last"] == ["1"]
                assert limited["wos"]["batch"] == dict(first=1,last=1,capacity=3)
                assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
            for site.case in ("retired", "added", "late-results"):
                submitted = len(site.queries)
                before = len(site.files)
                changed = search(*args, "--limit", "1")
                assert len(site.queries) == submitted + 1
                assert changed["retrieved"] == 1 and len(site.files) == before + 1
                assert site.files[-1]["fields"] == site.files[0]["fields"]
                assert site.files[-1]["saves"] == ["2"]
            for name, problem in [("missing", "wos_export_controls"), ("duplicate", "wos_export_controls"),
                                  ("disabled", "wos_export_controls"), ("wrong-fields", "wos_export_controls"),
                                  ("locked-range", "wos_export_controls"), ("limited", "wos_service_error"),
                                  ("no-cap", "wos_export_range"), ("sort", "wos_result_unconfirmed"),
                                  ("other-set", "wos_result_unconfirmed"),
                                  ("replacement", "wos_result_unconfirmed"), ("wrong-site", "wos_download_unconfirmed"),
                                  ("old-blob", "wos_download_unconfirmed"), ("canceled-link", "wos_download_unconfirmed"),
                                  ("unrelated", "wos_download_unconfirmed"),
                                  ("double", "wos_download_unconfirmed")]:
                print("refusal", name)
                site.case = name
                start = trace.stat().st_size
                before = len(site.files)
                failed = search(*args, failure=True)["search_id"]
                detail = search("show", failed)
                assert detail["first_problem"] == problem and detail["wos"]["total"] == 2, detail
                assert search("results", failed) == []
                assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
                if name == "limited":
                    assert site.paths.count("/limited") == 1
                    assert "export.gesture_sent" not in trace.read_text()[start:]
                    # The retained results page is still blocked. Give the next case a clean service page.
                    assert access("prepare", sid)["latest"]["outcome"] == "Opened"
                if name == "unrelated":
                    assert len(site.files) == before + 1 and "/expected" not in site.paths
                elif name in ("canceled-link", "double"):
                    assert len(site.files) <= before + 1
                else:
                    assert len(site.files) == before
            site.query_mode, site.case = "no-sort", "no-display"
            plain = search(*args)
            assert plain["confirmed"] == 2 and "sort" not in plain["wos"], plain
            site.query_mode = "hits"
            site.case = "reverted"
            reverted = search(*args, failure=True)["search_id"]
            assert search("results", reverted) == []
            site.case = "broken"
            broken = search(*args, failure=True)["search_id"]
            detail = search("show", broken)
            assert detail["first_problem"] == {"wos_export":"missing_end"}
            assert detail["retrieved"] == 2 and detail["valid"] == 0
            assert search("results", broken) == []
            site.case = "capacity"
            complete = search(*args)
            assert complete["state"] == "completed" and complete["retrieved"] == 2
            assert [(r["first"], r["last"]) for r in site.files[-2:]] == [(["1"], ["1"]), (["2"], ["2"])]
            assert complete["wos"]["batches"] == [dict(first=i,last=i,capacity=1,retrieved=1,valid=1) for i in [1,2]]
            site.case = "groups"
            site.holding, site.release = threading.Event(), threading.Event()
            active = search(*args, "--limit", "6", "--background")["search_id"]
            try:
                assert site.holding.wait(10)
                first = search("results", active)
                old, disputed, good = [r["candidate_id"] for r in first]
                assert old == candidate
                search("exclude", session, good)
                receipts = search("select", session, old, disputed, good)
                assert receipts[0]["paper_id"] == selected["paper_id"]
                assert not invoke("library","show",selected["paper_id"],"--abstract")["bibliography"].get("abstract_text")
                assert [r["outcome"] for r in receipts[1:]] == ["search_in_progress"] * 2
                assert search("candidate", good)["decision"] == "excluded"
                search("pending", session, good)
            finally:
                site.release.set()
            final = search("wait", active)
            assert final["limited"] and final["retrieved"] == 6 and final["valid"] == 5
            assert final["confirmed"] == 3
            assert [(b["first"], b["last"], b["capacity"]) for b in final["wos"]["batches"]] == [(1,3,3),(4,6,4)]
            assert [r["saves"] for r in site.files[-2:]] == [["2"], ["4"]]
            rows = search("results", active)
            assert rows[1]["conflict"] and rows[3]["conflict"] and not rows[5]["candidate_id"]
            assert rows[2]["candidate_id"] == rows[4]["candidate_id"] == good
            assert search("select", session, good)[0]["paper_id"]
            site.case = ""
            assert invoke("library","show",selected["paper_id"],"--abstract")["bibliography"]["abstract_text"]["value"]=="New summary"
            site.case = "pmids"
            disputed=search(*args)
            assert disputed["valid"]==2 and disputed["confirmed"]==0
            assert all(r["conflict"] for r in search("results",disputed["search_id"]))
            site.case = "corrupt"
            partial = search(*args)
            assert partial["state"]=="partial" and partial["retrieved"]==2 and partial["confirmed"]==1
            assert partial["wos"]["batches"][1]["problem"]=={"wos_export":"missing_end"}
            assert len(search("results",partial["search_id"]))==1
            site.case = "article"
            paper_search=search(*args,"--limit","1")
            row,=search("results",paper_search["search_id"])
            receipt,=search("select",session,row["candidate_id"])
            automatic=invoke("completion","wait",receipt["completion_id"])
            web=automatic["web"]
            assert web["pdf"]["target"]=={"doi":"10.1234/recovery"} and web["pdf"]["coverage"]=="found"
            assert web["dates"][0]["date"]=={"day":[2024,2,29]}
            book=invoke("library","show","WOS:1530","--abstract")
            assert book["paper_id"]==receipt["paper_id"]
            assert book["bibliography"]["abstract_text"]["value"]=="Article after selection"
            assert site.paths.count("/article")==1
            site.case = "challenge"
            for action in ["reload", "continue", "cancel"]:
                site.action=action
                site.release, site.blocked = threading.Event(), threading.Event()
                active = search(*args, "--background")["search_id"]
                try:
                    assert site.blocked.wait(8)
                    wait_for(lambda: search("status",active)["wos"].get("intervention"))
                    assert len(search("results",active)) == 1
                    if action=="cancel":
                        assert search("cancel",active)["accepted"]
                        cancelled=search("wait",active)
                        assert cancelled["state"]=="cancelled" and cancelled["confirmed"]==1
                        continue
                finally:
                    site.release.set()
                settled=search("wait",active)
                if action=="reload":
                    assert settled["state"]=="partial" and settled["first_problem"]=="wos_result_unconfirmed"
                    assert settled["confirmed"]==1
                else:
                    assert settled["state"]=="completed" and settled["confirmed"]==2
            site.case = ""
            site.slow = True
            start = trace.stat().st_size
            slow = search(*args, "--background")["search_id"]
            wait_for(lambda: any(home.glob("ai4ld-export-*/*")))
            assert access("status", sid)["page"]["occupied"]
            assert search("cancel", slow)["accepted"]
            assert search("wait", slow)["state"] == "cancelled"
            assert site.stopped.wait(3)
            assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
            assert search("results", slow) == []
            check_export(start, "task.cancelled", "download.request", "download.cancelled", "page.closed")
            site.slow = False
            submitted = len(site.queries)
            site.query_mode = "pending"
            search(*args, "--background")
            wait_for(lambda: len(site.queries) == submitted + 1)
            search("session", "delete", session)
            wait_for(lambda: not (access("status", sid)["page"] or {}).get("occupied"))
            assert invoke("library","show","WOS:1530")["paper_id"]==receipt["paper_id"]
            wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
            site.case, site.query_mode = "lost", "hits"
            session = search("session","create")["session_id"]
            args[1]=session
            site.blocked.clear()
            site.release.clear()
            with subprocess.Popen([*cli, "--execution-runtime"], cwd=home, env=env,
                                  stdout=subprocess.PIPE) as runtime:
                try:
                    assert runtime.stdout.read(1)
                    active=search(*args,"--background")["search_id"]
                    assert site.blocked.wait(8)
                    wait_for(lambda: search("status",active)["wos"].get("intervention"))
                finally:
                    runtime.kill()
                    runtime.wait(timeout=5)
                    site.release.set()
            lost=search("status",active)
            assert lost["execution_problem"]=="executor_lost" and "intervention" not in lost["wos"]
            assert invoke("library","show","pmid:1510001",failure=True)["code"]=="paper_not_found"
            new,=search("results",active)
            assert search("select",session,new["candidate_id"])[0]["paper_id"]==selected["paper_id"]
            assert invoke("library","show","pmid:1510001")["paper_id"]==selected["paper_id"]
            window = window_id(ui.app.pid, diagnose=True)
            assert window is None, (ui.app.pid, window)
        finally:
            monitor.terminate()
            observations = [initial_front, *monitor.communicate()[0].splitlines()]
            visible = f"visible {ui.app.pid}" in observations
            front = f"front {ui.app.pid}" in observations
            print("background host", ui.app.pid, "visible", visible, "front", front)
        assert monitor.returncode == -signal.SIGTERM
        assert not visible
        assert not front
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0
        events = ui.remaining_events()
        observed = trace.read_text()
        for stage in ("document.response status=200", "portal.match", "query.submitted", "query.confirmed",
                      "controls.fields", "controls.inputs", "page.hidden", "export.gesture_sent", "export.blob",
                      "service.retained", "service.acquired", "service.released",
                      "download.request", "download.matched", "download.completed", "download.cancelled",
                      "file.received", "task.cancelling", "page.closed"):
            assert stage in observed, stage
        assert not any(secret in observed for secret in ("http", "set-17", "127.0.0.1", str(home), sid))
        settings=[line for line in events if line.startswith("download setting at dispatch ")]
        assert len(settings)>2 and set(settings)=={"download setting at dispatch 3"}
        assert any(line.startswith("download update ") and line.split()[3:6] == ["0", "0", "1"] for line in events)
        assert any(line.startswith("download update ") and line.split()[3:7] == ["0", "1", "0", "138"] for line in events)
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    site.files = []
    site.case = ""
    site.slow = False
    site.stopped = threading.Event()
    site.paths = []
    site.queries = []
    site.query_mode = "hits"
    site.mode = "transparent" if BACKGROUND else "ok"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    except Exception:
        trace = Path(folder) / "trace.log"
        if trace.exists():
            print("Last task events:", *trace.read_text().splitlines()[-40:], sep="\n")
        raise
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
