"""Exercise CARSI configuration and preparation using loopback documents only."""
from http.server import ThreadingHTTPServer
from pathlib import Path
import tempfile
import threading
from urllib.parse import urlsplit

from portal import PRESELECT, DETAIL, Site as Portal
from browser import BACKGROUND, wait_for_button, access_cli, EVIDENCE, TEMP_ROOT, desktop, wait_for, paint_signal

SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(Portal):
    product = "INCITES 数据库"

    def do_GET(self):
        path = urlsplit(self.path).path
        if self.server.mode == "popup" and self.path == PRESELECT:
            self.server.pending.set()
            assert self.server.release.wait(20)
        if self.server.mode in ("popup", "same") and path != "/":
            return super().do_GET()
        self.server.paths.append(self.path)
        mode = self.server.mode
        omit_heading = mode.startswith("unheaded-")
        mode = mode.removeprefix("unheaded-")
        if (path == "/" and mode in ("login403", "verify403") or
                path == "/results" and mode in ("verify200", "denied200", "optional200")):
            self.send_response(403 if path == "/" else 200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            if mode == "optional200":
                self.wfile.write(b"""<title>Sign in to your institution</title><main><p>Article</p>
                    <aside><input type="password"></aside><div hidden class="g-recaptcha">Check</div></main>""")
                return
            if mode == "login403":
                heading = "Sign in to your institution"
                form = '<form method="post"><input type="password"><button>Login</button></form>'
            elif mode == "denied200":
                heading = "Access denied"
                form = ""
            else:
                heading = "Verify that you are human"
                form = '<form id="challenge-form"><div class="g-recaptcha">Check</div><button>Verify</button></form>'
            h1 = "" if omit_heading else f"<h1>{heading}</h1>"
            self.wfile.write(f"""<title>{heading}</title><main>{h1}
                <p>Access to this resource is restricted.</p>{form}</main>""".encode())
            return
        if path == "/" and mode == "processing":
            self.send_response(403)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<title>Just a moment...</title><main>Please wait for verification.</main>
              <script>setTimeout(()=>document.title='Checking your browser',500);
              setTimeout(()=>location.replace('http://localhost:'+location.port+'/verified'),3600)</script>""")
            return
        if path == "/" and mode == "disconnected":
            self.send_response(200)
            self.send_header("Content-Length", "1")
            self.send_header("Content-Length", "2")
            self.end_headers()
            return
        if path == "/" and mode == "other-path":
            self.send_response(302)
            self.send_header("Location", "/another")
            self.end_headers()
            return
        if path == "/another":
            self.send_response(403)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            # A same-document URL change cannot move the 403 back to the entry.
            self.wfile.write(f"""<main>Forbidden</main>
                <script>history.replaceState(null, "", "{self.server.entry}")</script>""".encode())
            return
        if path == "/" and mode in ("same", "self", "limited", "empty"):
            self.send_response(403)
            self.send_header("Content-Type", "text/html")
            if mode == "limited":
                self.send_header("Retry-After", "10")
            self.end_headers()
            if mode == "empty":
                self.wfile.write(b"<html><body><main></main></body></html>")
            else:
                self.wfile.write(b"<title>Forbidden</title>Access denied")
            if mode == "self":
                self.wfile.write(f"""<script>setTimeout(()=>location.href='http://localhost:{self.server.server_port}/verified',600)</script>""".encode())
            return
        if path == "/" and mode in ("idp", "ticket", "post", "post-fetch", "frame-post"):
            if mode in ("idp", "ticket"):
                self.send_response(302)
                self.send_header("Location", "/idp/profile/redirect" if mode == "idp" else "/return?ticket=once")
                self.end_headers()
                return
            if mode == "frame-post":
                self.send_response(403)
                self.send_header("Content-Type", "text/html")
                self.end_headers()
                self.wfile.write(b"""<main>Access denied</main><iframe name="posting" hidden></iframe>
                  <form action="/once" method="post" target="posting"></form>
                  <script>document.forms[0].submit()</script>""")
                return
            self.send_response(404)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            if mode == "post":
                self.wfile.write(b'<form action="/once" method="post"></form><script>document.forms[0].submit()</script>')
            else:
                self.wfile.write(b'<main>Not found</main><script>fetch("/once",{method:"POST"})</script>')
            return
        if path in ("/idp/profile/redirect", "/return"):
            self.send_response(302)
            self.send_header("Location", "/results")
        elif self.path == PRESELECT:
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
        if self.path == "/once":
            self.server.paths.append(self.path)
            self.send_response(303 if self.server.mode == "post" else 204)
            self.send_header("Location", "/results")
            self.end_headers()
            return
        if self.path != "/verified":
            return super().do_POST()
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
            server.entry = server.paths[0]
            for mode in ("empty", "other-path", "disconnected"):
                server.mode = mode
                before = len(server.paths)
                result = access("prepare", sid)
                paths = server.paths[before:]
                assert paths.count(server.entry) == 1 and paths.count("/another") == (mode == "other-path"), paths
                assert result["latest"]["outcome"] == "Failed" and result["page"] == opened["page"], result
                assert PRESELECT not in paths, (mode, paths, result)
            server.mode = "same"
            before = len(server.paths)
            pending = access("prepare", sid, "--background")["latest"]["id"]
            wait_for(lambda: {"stage":"waiting", "evidence":"http", "status":403} in
                     access("progress", pending)["latest"].get("access", []))
            access("cancel", pending)
            assert access("wait", pending)["latest"]["outcome"] == "Cancelled"
            assert PRESELECT not in server.paths[before:]
            before = len(server.paths)
            start = trace.stat().st_size
            opened = access("prepare", sid)
            paths = server.paths[before:]
            assert opened["latest"]["outcome"] == "Opened", (paths, opened)
            assert paths.count(PRESELECT) == paths.count(DETAIL) == paths.count("/click/17") == 1
            assert paths.count("/articles") == sum(p.startswith("/?") for p in paths) == 1
            assert opened["latest"]["target_page_id"] == opened["page"]["id"]
            assert opened["latest"] == access("status", sid)["last_success"]
            events = opened["latest"]["access"]
            assert events[0] == {"stage":"entry", "route":"wayfless"}
            assert {"stage":"waiting", "evidence":"http", "status":403} in events
            assert {"stage":"entry", "route":"portal", "reason":{"refused":403}} in events
            logs = [line.split() for line in trace.read_text()[start:].splitlines()]
            old, portal = [row for row in logs if row[3] in ("entry.wayfless", "entry.portal")]
            assert old[4] == portal[4] and old[2] != portal[2]
            assert any(row[2:4] == [old[2], "page.closed"] for row in logs[:logs.index(portal)])
            for mode in ("self", "processing", "limited"):
                server.mode = mode
                before = len(server.paths)
                result = access("prepare", sid)
                paths = server.paths[before:]
                assert PRESELECT not in paths and paths.count("/verified") == (mode != "limited"), paths
                assert result["latest"]["outcome"] == ("Opened" if mode != "limited" else "Failed"), result
                if mode != "limited":
                    opened = result
                if mode == "processing":
                    assert {"stage":"waiting", "evidence":"processing", "status":403} in opened["latest"]["access"]
            # Only the final GET is visible at landing, even after an IdP
            # redirect, one-use callback, or automatic form submission.
            for mode, expected in [("idp", "/idp/profile/redirect"), ("ticket", "/return?ticket=once"),
                                   ("post", "/once"), ("post-fetch", "/once"), ("frame-post", "/once")]:
                server.mode = mode
                before = len(server.paths)
                start = trace.stat().st_size
                failure = access("prepare", sid)
                paths = server.paths[before:]
                assert paths.count(expected) == 1, paths
                assert paths.count("/results") == (mode not in ("post-fetch", "frame-post")), paths
                assert trace.read_text()[start:].count("document.post") == (mode == "post")
                assert failure["latest"]["outcome"] == "Failed" and failure["page"] == opened["page"]
                assert PRESELECT not in paths, (mode, paths, failure["latest"])
                assert "once" not in str(failure)
            server.mode = "popup"
            start = len(server.paths)
            config = access("show")
            first = access("prepare", sid, "--portal", "--background")["latest"]["id"]
            assert server.pending.wait(10)
            shared = access("prepare", sid, "--background")["latest"]["id"]
            other = access("prepare", sid, "--portal", "--background")["latest"]["id"]
            access("cancel", first)
            assert access("wait", first)["latest"]["outcome"] == "Cancelled"
            server.release.set()
            opened = access("wait", other)
            server.release.clear()
            assert access("wait", shared)["page"] == opened["page"]
            paths = server.paths[start:]
            assert opened["latest"]["outcome"] == "Opened", (opened, paths)
            assert paths.count(PRESELECT) == paths.count(DETAIL) == paths.count("/click/17") == 1, paths
            assert paths.count("/articles") == 1 and not any(p.startswith("/?") for p in paths)
            assert opened["latest"]["access"][0] == {"stage":"entry", "route":"portal", "reason":"explicit"}
            assert opened["latest"]["target_page_id"] == opened["page"]["id"]
            assert opened["latest"] == access("status", sid)["last_success"]
            assert config == access("show")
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
            for mode, evidence in [("verify403", "challenge_page"), ("login403", "authentication"),
                                   ("unheaded-verify403", "challenge_page"), ("unheaded-login403", "authentication"),
                                   ("verify200", "challenge_page"), ("unheaded-verify200", "challenge_page")]:
                server.mode = mode
                before = len(server.paths)
                attempt = access("prepare", sid, "--background")["latest"]["id"]
                wait_for(lambda: access("progress", attempt)["latest"].get("interventions"))
                access("cancel", attempt)
                cancelled = access("wait", attempt)["latest"]
                assert cancelled["outcome"] == "Cancelled" and PRESELECT not in server.paths[before:]
                assert {"stage":"intervention", "evidence":evidence, "status":int(mode[-3:])} in cancelled["access"]
            server.mode = "denied200"
            assert access("prepare", sid)["latest"]["outcome"] == "Failed"
            server.mode = "optional200"
            assert access("prepare", sid)["latest"]["outcome"] == "Opened"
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
            assert reason in diagnostic and "Portal" in diagnostic, diagnostic
            routes = [e for e in failed["latest"]["access"] if e["stage"] == "entry"]
            cause = {"wrong":"wrong_host", "initiator":"initiator"}.get(mode) or {"refused":int(mode)}
            assert routes == [{"stage":"entry", "route":"wayfless"},
                              {"stage":"entry", "route":"portal", "reason":cause}], routes
            assert server.paths[before:].count("/resource/resource.php") == 1, mode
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
        if BACKGROUND:
            issue = access("prepare", sid, "--portal", "--background", failure="access_conflict")
            assert "WAYFless" in issue["message"] and "Portal" in issue["message"]
            assert access("status", sid)["latest"]["id"] == pending["latest"]["id"]
            assert PRESELECT not in server.paths[before:]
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
            if paths:
                category = "missing_parameter" if product == "GALE数据库" else "no_template"
                assert failure["access"][0] == {"stage":"entry", "route":"portal", "reason":category}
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
    site.pending = threading.Event()
    site.release = threading.Event()
    site.mode = "normal"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
