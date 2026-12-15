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


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/https/api.openalex.org/"):
            self.send_error(404)
            return
        self.server.paths.append(self.path)
        if self.path.startswith("/https/doi.org/api/handles/"):
            data = json.dumps({"values": [
                {"type": "HS_ADMIN", "data": {"value": "https://onlinelibrary.wiley.com"}},
                {"type": "URL", "data": {"value": "https://journals.sagepub.com/doi/10.1234/example"}}
            ]}).encode()
        elif self.path == SAGE:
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

    rows = [dict(DOI="10.1234/example", type="journal-article", title=["Publisher"],
                 abstract="<p>Abstract</p>")]
    session = query("search", "session", "create")["session_id"]
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": session, "AI4LD_SAMPLE_CROSSREF": json.dumps(rows)},
                   check=True, timeout=15)
    with desktop(home, env) as ui:
        candidate = query("search", "candidates", session)[0]["candidate_id"]
        selected = query("search", "select", session, candidate)[0]
        if selected.get("completion_id"):
            query("completion", "wait", selected["completion_id"])
        paper = selected["paper_id"]
        assert query("library", "show", paper, "--abstract")["bibliography"]["abstract_text"]
        site.paths.clear()
        receipt = query("material", "body", paper)
        task = query("material", "wait", receipt["acquisition_id"])
        print(task, site.paths)
        assert site.paths == ["/https/doi.org/api/handles/10.1234/example", SAGE]
        assert not task["fallback"] and task["attempts"][0]["rule"] == "R005"
        assert Path(task["material"]["path"]).read_bytes() == PDF
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    site.paths = []
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        exercise(Path(root) / "home", site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
