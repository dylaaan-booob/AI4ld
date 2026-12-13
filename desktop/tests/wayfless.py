"""Exercise CARSI configuration and preparation using loopback documents only."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit

from browser import BACKGROUND, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for, paint_signal

SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        self.server.paths.append(self.path)
        if path == "/resource/resource.php":
            self.send_response(400)
        elif path in ("/", "/saml/login") and self.server.mode in ("initiator", "404", "410", "403"):
            self.send_response(200 if self.server.mode == "initiator" else int(self.server.mode))
        elif path in ("/", "/saml/login", "/Shibboleth.sso/Login", "/api/authorize", "/apps/menu"):
            self.send_response(302)
            self.send_header("Location", "/federation")
        elif path == "/federation":
            self.send_response(302)
            role = self.server.mode
            host = "127.0.0.1" if role == "wrong" else "localhost"
            destination = "/idp/profile/continue" if role == "intervention" else "/results"
            self.send_header("Location", f"http://{host}:{self.server.server_port}{destination}")
        else:
            if path == "/release":
                assert self.server.release.wait(20)
            self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if path == "/idp/profile/continue":
            self.wfile.write(b"""<title>Institution</title><main>Complete verification</main>
              <button style="position:absolute;left:0;top:0;width:180px;height:70px"
                onclick="window.open('/results')">Continue</button>""")
            if BACKGROUND:
                self.wfile.write(b"<script>fetch('/release').then(() => location.replace('/results'))</script>")
            else:
                self.wfile.write(paint_signal(button=True))
        if path in ("/resource/resource.php", "/results", "/", "/saml/login"):
            self.wfile.write(b"<title>Citation index</title><main>Publications</main>")


def visit(home, server):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="webofscience.com,nature.com,read.example,"
                                        "link.gale.com,pcip.zhitongda.cn,statista.com",
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args, failure=None):
        result = subprocess.run([cli, "access", *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=15)
        if failure is not None:
            assert result.returncode == 1 and not result.stdout, result.stderr
            diagnostic = json.loads(result.stderr)
            assert diagnostic["code"] == failure, diagnostic
            return diagnostic
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    school = access("institution", SCHOOL)
    service, = access("add", "--carsi", "Web of Science")["services"]
    sid = service["id"]
    with desktop(home, env) as ui:
        opened = access("prepare", sid)
        assert opened["latest"]["outcome"] == "Opened" and opened["prepared"], opened
        assert opened["latest"]["target_page_id"] == opened["page"]["id"]
        assert opened["page"]["original_document"]
        assert server.paths[:3] == [
            "/?auth=ShibbolethIdPForm&entityID=https%3A%2F%2Fidp.xmu.edu.cn%2Fidp%2Fshibboleth"
            "&target=https%253A%252F%252Fwww.webofknowledge.com%252F%253FDestApp%253DUA"
            "&ShibFederation=ChineseFederation&DestApp=UA", "/federation", "/results"]
        wait_for(lambda: ui.view()["tabs"] == ["Citation index"])
        nature = access("add", "--carsi", "NATURE")["services"][-1]["id"]
        server.mode = "initiator"
        stuck = access("prepare", nature)["latest"]
        assert stuck["outcome"] == "Failed" and "发起页" in stuck["error"], stuck
        server.mode = "normal"
        for mode, reason in [("wrong", "目标主机"), ("initiator", "发起页"),
                             ("404", "404"), ("410", "410"), ("403", "403")]:
            server.mode = mode
            before = len(server.paths)
            failed = access("prepare", sid)
            assert failed["latest"]["outcome"] == "Failed", failed
            assert failed["page"] == opened["page"]
            diagnostic = failed["latest"]["error"]
            assert reason in diagnostic and ("Portal" in diagnostic) == (mode != "403"), diagnostic
            assert server.paths[before:].count("/resource/resource.php") == (mode != "403"), mode
            assert sum(path.startswith("/?") for path in server.paths[before:]) == 1
        server.mode = "normal"
        server.mode = "intervention"
        before = len(server.paths)
        ui.step("access")
        wait_for(lambda: "403" in ui.view()["access"])
        ui.step("prepare-service")
        wait_for(lambda: "/idp/profile/continue" in server.paths[before:])
        wait_for(lambda: ui.view()["requests"])
        pending = access("status", sid)
        request, = pending["latest"]["interventions"]
        assert not request["presented"] and pending["page"] == opened["page"]
        switch = ["institution", "https://idp.afc.edu.cn/idp/shibboleth", "--revision", school["institution_revision"]]
        conflict = access(*switch, failure="access_conflict")
        assert sid in conflict["message"] and pending["latest"]["id"] in conflict["message"]
        assert access("show")["idp_entity_id"] == SCHOOL
        original = request["page"]["id"]
        if BACKGROUND:
            server.release.set()
        else:
            access("present", sid, request["id"], request["revision"])
            wait_for(lambda: "/painted/idp/profile/continue" in server.paths)
            wait_for(lambda: ui.view().get("selected") == "任务 · Institution")
            ui.screenshot("wayfless-intervention")
            ui.step(f"article {original}")
        wait_for(lambda: access("status", sid)["latest"]["outcome"] in ("Opened", "Failed"))
        resumed = access("status", sid)
        assert resumed["latest"]["outcome"] == "Opened", resumed
        assert resumed["latest"]["id"] == pending["latest"]["id"]
        assert resumed["latest"]["target_page_id"] == resumed["page"]["id"]
        assert (original == resumed["page"]["id"]) == BACKGROUND
        assert sum(p.startswith("/?") for p in server.paths[before:]) == 1
        wait_for(lambda: not ui.view()["requests"] and ui.view()["tabs"] == ["Citation index"])
        if not BACKGROUND:
            ui.step("access")
            wait_for(lambda: "目标已打开" in ui.view()["access"])
            ui.screenshot("wayfless-opened")
        server.mode = "normal"
        for product, reason in [("化学化工新闻", "无 WAYFless 模板"),
                                ("GALE数据库", "缺少 WAYFless 参数"),
                                ("中国科学院文献情报中心期刊分区表", "停止运行")]:
            other = access("add", "--carsi", product)["services"][-1]
            before = len(server.paths)
            failure = access("prepare", other["id"])["latest"]
            assert failure["outcome"] == "Failed" and reason in failure["error"], failure
            paths = [p for p in server.paths[before:] if p != "/favicon.ico"]
            assert paths == ([] if "停止运行" in reason else ["/resource/resource.php"]), paths
        for product, params, expected in [
            ("GALE数据库", ["--gale-location-id", "A/B +中"], "/apps/menu?u=A%2FB%20%2B%E4%B8%AD"),
            ("智通达纸电全链一体化平台", ["--product-tenant-id", "A/B +"],
             "%26state%3DA%252FB%2520%252B"),
            ("龙源电子阅览室", ["--institution-resource-url", "https://read.example/part%2Fkeep?q=x"],
             "&state=https%3A%2F%2Fread.example%2Fpart%252Fkeep%3Fq%3Dx&idp=https%3A%2F%2Fidp.xmu.edu.cn"),
            ("Statista", [], "&target=https%3A%2F%2Fshibboleth.statista.com%2Findex.php%3Fidp%3D"
             "aHR0cHM6Ly9pZHAueG11LmVkdS5jbi9pZHAvc2hpYmJvbGV0aA%253D%253D"),
        ]:
            other = access("add", "--carsi", product, *params, "--institution-revision",
                           school["institution_revision"])["services"][-1]
            before = len(server.paths)
            status = access("prepare", other["id"])
            assert status["prepared"], status
            assert any(expected in p for p in server.paths[before:]), product
        assert access("prepare", nature)["prepared"]
        changed = access(*switch)
        assert changed["idp_entity_id"] == switch[1]
        wait_for(lambda: not ui.view()["tabs"])
        for service_id in (sid, nature, other["id"]):
            current = access("status", service_id)
            assert not current["prepared"] and not current["page"] and not current["latest"], current
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    site.paths = []
    site.release = threading.Event()
    site.mode = "normal"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
