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
                page = '<div data-ta="search-info" data-ta-search-info-count="1,234">Results</div>'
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
    cli = command[0].with_name("ai4ld-loopback")

    def search(*args, failure=False):
        result = subprocess.run([cli, "search", *args], cwd=home, env=env,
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
            assert result["state"] == "partial" and result["retrieved"] == 0
            assert result["wos"]["total"] == 1234 and result["first_problem"] == "wos_not_exported"
            assert search("show", result["search_id"])["wos"] == result["wos"]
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
            wait_for(lambda: not access("status", sid)["page"]["occupied"])
            assert len(site.queries) == 3
            for mode, issue in [("auth", "wos_authentication_required"), ("server", "wos_service_error")]:
                site.mode = mode
                sid_query = search(*args, "--background")["search_id"]
                wait_for(lambda: search("status", sid_query)["state"] != "running")
                settled = search("wait", sid_query)
                assert settled["first_problem"] == issue and settled["wos"]["total"] is None
            assert len(search("history", session)) == 7
            assert len(site.queries) == 5 and sum(p.startswith("/?") for p in site.paths) == 1
            site.mode = "pending"
            search(*args, "--background")
            wait_for(lambda: len(site.queries) == 6)
            search("session", "delete", session)
            wait_for(lambda: not access("status", sid)["page"]["occupied"])
            assert window_id(ui.app.pid) is None
        finally:
            monitor.terminate()
            observations = monitor.communicate()[0].splitlines()
            assert monitor.returncode == -signal.SIGTERM
            assert f"visible {ui.app.pid}" not in observations and f"front {ui.app.pid}" not in observations
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    site.paths = []
    site.queries = []
    site.mode = "hits"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
