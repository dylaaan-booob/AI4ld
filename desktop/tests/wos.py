"""WoS searches through the execution service and a hidden real CEF host."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit
import json
import signal
import subprocess
import tempfile
import threading

from browser import EVIDENCE, TEMP_ROOT, access_cli, desktop, probe, wait_for, window_id

ZERO = '<app-advanced-search-form><div class="search-error" role="alert"><b>Your search found no results.</b></div></app-advanced-search-form>'
ADVANCED = "/wos/woscc/advanced-search"
SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        site = self.server
        site.paths.append(self.path)
        if url.path == "/file":
            assert not url.fragment
            request = parse_qs(url.query)
            site.files.append(request)
            print("native file request", request)
            text = "FN Clarivate Analytics Web of Science\nVR 1.0\n"
            for i in range(int(request["first"][0]), int(request["last"][0]) + 1):
                text += f"PT J\nTI Record {i}\nUT WOS:100{i}\nSN 0028-0836\nER\n"
            data = (text + "EF\n").encode()
            if site.case == "broken":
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
        if url.path == "/":
            self.send_response(302)
            self.send_header("Location", f"http://localhost:{site.server_port}/welcome")
        else:
            self.send_response(200)
            if url.path == "/welcome":
                page = "<main>Web of Science</main>"
            if url.path == ADVANCED:
                page = """<main>Core Collection</main><textarea id="advancedSearchInputArea"></textarea>
                  <button data-ta="run-search" onclick="run()">Search</button>
                  <script>async function run(){
                    const reply = await fetch('/submit?q='+encodeURIComponent(advancedSearchInputArea.value));
                    const mode = await reply.text();
                    if(mode==='zero')document.body.insertAdjacentHTML("beforeend", '__ZERO__');
                    if(mode==='auth')document.body.innerHTML='<div role="alert">Verification required</div>';
                    if(mode==='server')document.body.innerHTML='<div>Server.unexpectedError</div>';
                    if(mode==='hits')location.href='/wos/woscc/summary/set-17/relevance/1';
                  }</script>""".replace("__ZERO__", ZERO)
                if site.mode == "stale":
                    page += ZERO
            if url.path == "/submit":
                site.queries.append(parse_qs(url.query)["q"][0])
                page = "hits" if site.mode == "stale" else site.mode
            if url.path.startswith("/wos/woscc/summary/"):
                page = Path(__file__).with_name("wos-export.html").read_text().replace("__CASE__", site.case)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(page.encode())


def visit(home, site):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="webofscience.com",
               AI4LD_TEST_URL=f"http://127.0.0.1:{site.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    command, access = access_cli(home, env)
    # The CLI's execution service may schedule metadata completion after selection.
    # Only the separate CEF host needs IP access to our HTTP fixture.
    cli = ["/usr/bin/sandbox-exec", "-p",
           '(version 1)(allow default)(deny network-outbound (remote ip "*:*"))',
           command[0].with_name("ai4ld-loopback")]

    def search(*args, failure=False):
        result = subprocess.run([*cli, "search", *args], cwd=home, env=env,
                                capture_output=True, text=True, timeout=25)
        print(*args, result.returncode, result.stdout, result.stderr)
        assert result.returncode == int(failure)
        return json.loads(result.stderr.splitlines()[-1] if failure else result.stdout)

    access("institution", SCHOOL)
    sid = access("add", "--carsi", "Web of Science")["services"][0]["id"]
    session = search("session", "create")["session_id"]
    args = ["keyword", session, "--provider", "wos", "--search", "TS=(cat* NEAR/2 dog) OR TI=(fish)",
            "--from", "2024-02-29", "--to", "2024-03-01", "--issn", "14764687", "00280836"]
    with desktop(home, env) as ui, subprocess.Popen([probe("focus")], stdout=subprocess.PIPE, text=True) as monitor:
        try:
            assert monitor.stdout.readline().startswith("front ")
            result = search(*args)
            assert site.queries == ["(TS=(cat* NEAR/2 dog) OR TI=(fish)) AND IS=(0028-0836 OR 1476-4687) AND DOP=2024-02-29/2024-03-01"]
            assert result["state"] == "completed" and result["retrieved"] == 2
            assert result["wos"]["total"] == 2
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
            site.mode = "stale"
            stale = search(*args, failure=True)
            assert search("show", stale["search_id"])["first_problem"] == "wos_stale_results"
            assert len(site.queries) == 1
            site.mode = "zero"
            zero = search(*args)
            assert zero["state"] == "completed" and zero["wos"]["total"] == 0
            assert len(site.queries) == 2
            assert sum(p.startswith("/?") for p in site.paths) == 1
            site.mode = "pending"
            ongoing = search(*args, "--background")["search_id"]
            wait_for(lambda: len(site.queries) == 3)
            assert access("status", sid)["page"]["occupied"]
            assert search("status", ongoing)["state"] == "running"
            other = search(*args, failure=True)
            assert search("show", other["search_id"])["first_problem"] == "wos_page_busy"
            assert access("prepare", sid)["latest"]["outcome"] == "Failed"
            assert search("cancel", ongoing)["accepted"]
            assert search("wait", ongoing)["state"] == "cancelled"
            wait_for(lambda: not (access("status", sid)["page"] or {}).get("occupied"))
            expected_entries = 1 if access("status", sid)["page"] else 2
            assert len(site.queries) == 3
            for mode, issue in [("auth", "wos_authentication_required"), ("server", "wos_service_error")]:
                site.mode = mode
                sid_query = search(*args, "--background")["search_id"]
                wait_for(lambda: search("status", sid_query)["state"] != "running")
                settled = search("wait", sid_query)
                assert settled["first_problem"] == issue and settled["wos"]["total"] is None
            assert len(search("history", session)) == 7
            assert len(site.queries) == 5 and sum(p.startswith("/?") for p in site.paths) == expected_entries
            site.mode = "hits"
            site.case = "blob"
            limited = search(*args, "--limit", "1")
            assert limited["limited"] and limited["retrieved"] == 1
            assert site.files[-1]["last"] == ["1"]
            assert limited["wos"]["batch"] == dict(first=1,last=1,capacity=3)
            assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
            for name, problem in [("missing", "wos_export_controls"), ("duplicate", "wos_export_controls"),
                                  ("disabled", "wos_export_controls"), ("wrong-fields", "wos_export_controls"),
                                  ("no-cap", "wos_export_range"), ("sort", "wos_result_unconfirmed"),
                                  ("replacement", "wos_result_unconfirmed"), ("wrong-site", "wos_download_unconfirmed"),
                                  ("unrelated", "wos_download_unconfirmed"), ("double", "wos_download_unconfirmed")]:
                print("refusal", name)
                site.case = name
                failed = search(*args, failure=True)["search_id"]
                detail = search("show", failed)
                assert detail["first_problem"] == problem and detail["wos"]["total"] == 2
                assert search("results", failed) == []
                assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
                if name != "double":
                    assert len(site.files) == 2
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
            partial = search(*args)
            assert partial["state"] == "partial" and partial["retrieved"] == 1
            assert partial["first_problem"] == "possibly_truncated"
            assert partial["wos"]["batch"] == dict(first=1,last=1,capacity=1)
            site.case = ""
            site.slow = True
            slow = search(*args, "--background")["search_id"]
            wait_for(lambda: any(home.glob("ai4ld-export-*/*")))
            assert access("status", sid)["page"]["occupied"]
            assert search("cancel", slow)["accepted"]
            assert search("wait", slow)["state"] == "cancelled"
            assert site.stopped.wait(3)
            assert not list(home.glob("ai4ld-export-*")), list(home.glob("ai4ld-export-*/*"))
            assert search("results", slow) == []
            site.slow = False
            submitted = len(site.queries)
            site.mode = "pending"
            search(*args, "--background")
            wait_for(lambda: len(site.queries) == submitted + 1)
            search("session", "delete", session)
            wait_for(lambda: not (access("status", sid)["page"] or {}).get("occupied"))
            assert window_id(ui.app.pid) is None
        finally:
            monitor.terminate()
            observations = monitor.communicate()[0].splitlines()
            assert monitor.returncode == -signal.SIGTERM
            assert f"visible {ui.app.pid}" not in observations and f"front {ui.app.pid}" not in observations
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0
        events = ui.remaining_events()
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
    site.mode = "hits"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
