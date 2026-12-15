"""Exercise CARSI configuration and preparation using loopback documents only."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import tempfile
import threading
from urllib.parse import urlsplit

from portal import PRESELECT
from browser import BACKGROUND, wait_for_button, access_cli, EVIDENCE, TEMP_ROOT, desktop, wait_for, paint_signal

SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        self.server.paths.append(self.path)
        if self.path == PRESELECT:
            self.send_response(302)
            self.send_header("Location", "/resource/resource.php")
        elif path == "/resource/resource.php":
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
        elif path == "/results" and self.server.mode.startswith("dynamic"):
            self.send_response(int(self.server.mode[-3:]))
            self.send_header("Cf-Mitigated", "Challenge")
        else:
            if path == "/release":
                assert self.server.release.wait(20)
            self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if path == "/results" and self.server.mode.startswith("dynamic"):
            self.wfile.write("""<title>进一步检查</title><main>请稍候。正在验证连接。</main>
              <script>setTimeout(() => location.replace('/verified'), 1200)</script>""".encode())
            return
        if path == "/results" and self.server.mode == "institution-error":
            # Real Clarivate response was HTTP 200 with an error in the h1.
            self.wfile.write(b"<title>Web of Science</title><div><h1>An error has occurred with this Institutional Sign In request.</h1></div>")
            return
        if path == "/results" and self.server.mode == "redirect":
            self.wfile.write(b"""<script>addEventListener('load', () => setTimeout(
                () => location.replace('/verification'), 0))</script>""")
            return
        if path == "/results" and self.server.mode == "early-redirect":
            self.wfile.write(b"""<form action="/verified" method="post"></form>
                <script>document.forms[0].submit()</script>""")
            return
        if path == "/verification" or path == "/results" and self.server.mode == "captcha":
            self.wfile.write(b"""<title>Web of Science</title>
              <main><p>Complete the verification below.</p><div class="h-captcha">Verification required</div></main>
              <script>fetch('/release').then(() => location.replace('/verified'))</script>""")
            return
        if path == "/verified":
            self.wfile.write(b"<title>Citation index</title><main>Publications</main>")
        if path == "/idp/profile/continue":
            self.wfile.write(b"""<title>Institution</title><main style="padding-top:70px">Complete verification</main>
              <button style="position:absolute;left:0;top:0;width:180px;height:70px"
                onclick="window.open('/results')">Continue</button>""")
            if BACKGROUND:
                self.wfile.write(b"<script>fetch('/release').then(() => location.replace('/results'))</script>")
            else:
                self.wfile.write(paint_signal(button=True))
        if path in ("/resource/resource.php", "/results", "/", "/saml/login"):
            self.wfile.write(b"<title>Citation index</title><main>Publications</main>")


    def do_POST(self):
        assert self.path == "/verified"
        self.do_GET()


def visit(home, server):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="incites.clarivate.com,nature.com,read.example,"
                                        "link.gale.com,pcip.zhitongda.cn,statista.com",
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    trace = home / "trace.log"
    trace.touch(mode=0o600)
    _, access = access_cli(home, env)

    school = access("institution", SCHOOL)
    service, = access("add", "--carsi", "INCITES 数据库")["services"]
    sid = service["id"]
    with desktop(home, env) as ui:
        opened = access("prepare", sid)
        assert opened["latest"]["outcome"] == "Opened" and opened["prepared"], opened
        assert opened["latest"]["target_page_id"] == opened["page"]["id"]
        assert opened["page"]["original_document"]
        assert server.paths[:3] == [
            "/?auth=ShibbolethIdPForm2_IC2&entityID=https%3A%2F%2Fidp.xmu.edu.cn%2Fidp%2Fshibboleth"
            "&ShibFederation=ChineseFederation", "/federation", "/results"]
        wait_for(lambda: ui.view()["tabs"] == ["Citation index"])
        if BACKGROUND:
            for code in (403, 200, 503):
                server.mode = f"dynamic{code}"
                start = len(server.paths)
                opened = access("prepare", sid)
                assert opened["latest"]["outcome"] == "Opened", opened
                assert server.paths[start:].count("/results") == server.paths[start:].count("/verified") == 1
                assert sum(p.startswith("/?") for p in server.paths[start:]) == 1
                history = opened["latest"]["access"]
                assert history[0] == {"stage":"entry", "route":"wayfless"}
                assert {"stage":"waiting", "evidence":"challenge_header", "status":code} in history
                assert {"stage":"document_replaced"} in history
                assert not any(e["stage"]=="intervention" for e in history)
                assert opened["latest"] == access("status", sid)["last_success"]
                observed = trace.read_text()
                assert observed.count(f"access.challenge_header status={code}") == 1, observed
                assert not any(s in observed for s in ("http:", "entityID", "127.0.0.1", "进一步检查", "请稍候"))
            server.mode = "early-redirect"
            before = len(server.paths)
            opened = access("prepare", sid)
            assert opened["latest"]["outcome"] == "Opened", opened
            assert server.paths[before:].count("/verified") == 1
            assert server.paths[before:].count("/results") == 1
        server.mode = "institution-error"
        before = len(server.paths)
        failure = access("prepare", sid)
        assert "/results" in server.paths[before:]
        assert failure["latest"]["outcome"] == "Failed", failure
        assert "机构登录请求出错" in failure["latest"]["error"]
        assert failure["page"] == opened["page"]
        assert "/resource/resource.php" not in server.paths[before:]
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
            wait_for_button(ui, server, original, "/idp/profile/continue")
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
        for challenge in (["captcha", "redirect"] if BACKGROUND else []):
            server.mode = challenge
            server.release.clear()
            start = len(server.paths)
            attempt = access("prepare", sid, "--background")["latest"]["id"]
            def waiting():
                status = access("progress", attempt)["latest"]
                assert not status["settled"], (challenge, status, server.paths[start:])
                return status.get("interventions")
            wait_for(waiting)
            current = access("progress", attempt)["latest"]
            assert not current["interventions"][0]["presented"]
            server.mode = "normal"
            server.release.set()
            finished = access("wait", attempt)["latest"]
            assert finished["id"] == attempt and finished["outcome"] == "Opened", finished
            assert sum(path.startswith("/?") for path in server.paths[start:]) == 1
            assert server.paths[start:].count("/verified") == 1
            assert server.paths[start:].count("/verification") == int(challenge == "redirect")
        for product, reason in [("化学化工新闻", "无 WAYFless 模板"),
                                ("GALE数据库", "缺少 WAYFless 参数"),
                                ("中国科学院文献情报中心期刊分区表", "停止运行")]:
            other = access("add", "--carsi", product)["services"][-1]
            if product == "GALE数据库":
                gale = other
            before = len(server.paths)
            failure = access("prepare", other["id"])["latest"]
            assert failure["outcome"] == "Failed" and reason in failure["error"], failure
            paths = [p for p in server.paths[before:] if p != "/favicon.ico"]
            assert paths == ([] if "停止运行" in reason else [PRESELECT, "/resource/resource.php"]), paths
        for product, params, expected in [
            ("GALE数据库", ["--gale-location-id", "A/B +中"], "/apps/menu?u=A%2FB%20%2B%E4%B8%AD"),
            ("智通达纸电全链一体化平台", ["--product-tenant-id", "A/B +"],
             "%26state%3DA%252FB%2520%252B"),
            ("龙源电子阅览室", ["--institution-resource-url", "https://read.example/part%2Fkeep?q=x"],
             "&state=https%3A%2F%2Fread.example%2Fpart%252Fkeep%3Fq%3Dx&idp=https%3A%2F%2Fidp.xmu.edu.cn"),
            ("Statista", [], "&target=https%3A%2F%2Fshibboleth.statista.com%2Findex.php%3Fidp%3D"
             "aHR0cHM6Ly9pZHAueG11LmVkdS5jbi9pZHAvc2hpYmJvbGV0aA%253D%253D"),
        ]:
            action = ["update", gale["id"], "--revision", gale["revision"]] if product == "GALE数据库" else ["add"]
            services = access(*action, "--carsi", product, *params, "--institution-revision",
                              school["institution_revision"])["services"]
            other, = [s for s in services if s["entry"].get("production") == product]
            if product == "GALE数据库":
                assert other["id"] == gale["id"]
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
