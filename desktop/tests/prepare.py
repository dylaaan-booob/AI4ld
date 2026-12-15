"""Prepare a configured Direct entry through the CLI and trusted settings panel."""
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from queue import Queue
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit

from task import milestone
from browser import BACKGROUND, wait_for_button, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, paint_signal, wait_for


class Service(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        self.server.paths.append(path)
        if path == "/entry":
            self.send_response(302)
            self.send_header("Location", f"http://localhost:{self.server.server_port}/catalog?ticket=hidden-sample")
            self.end_headers()
            return
        if path == "/catalog" and self.server.mode == "article-title":
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<title>Attention Required in Coastal Research</title>
                <main><h1>Attention Required in Coastal Research</h1>Research report</main>
                <aside><input type=password></aside><div hidden class="h-captcha"></div>""")
            return
        if path == "/catalog" and self.server.mode in ("busy", "progress"):
            self.send_response(403)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"""<title>Journal</title><main>Publications</main>
              <aside><span id=t></span><div hidden class="h-captcha"></div></aside>
              <script>setInterval(() => t.textContent = Date.now(), 50)</script>""")
            if self.server.mode == "progress":
                self.wfile.write(b"""<script>
                    fetch('/state/' + document.visibilityState);
                    setTimeout(() => document.title = 'Just a moment...', 500);
                    setTimeout(() => location.replace('/record'), 3000);
                </script>""")
            return
        if path == "/catalog" and self.server.mode == "dynamic":
            self.send_response(403)
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(b"""<title>Journal</title><main>Archive</main>
                <script>setTimeout(() => {
                    document.body.innerHTML = '<div class="h-captcha">Verification required</div>';
                    fetch('/approval').then(() => location.reload());
                }, 450)</script>""")
            return
        if path == "/approval":
            assert self.server.approved.wait(20)
        challenge = self.server.mode == "challenge" and path == "/catalog"
        self.send_response(403 if self.server.mode == "error" or challenge else 200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if challenge:
            self.wfile.write(b"""<title>Verify you are human</title>
                <main style="padding-top:70px"><h1>Verify you are human</h1><p>Confirm access to this archive.</p>
                <form id="challenge-form"><button type="button" style="position:absolute;left:0;top:0;width:180px;height:70px"
                onclick="window.open('/confirm')">Verify</button></form></main>""")
            self.wfile.write(paint_signal(button=True))
            return
        if path == "/record":
            self.wfile.write(b"<title>Article record</title><main>Record</main>")
            return
        if path == "/confirm":
            self.wfile.write(b"""<title>Archive verification</title><h1>Access check</h1>
                <script>if (opener) fetch('/approval').then(() => {
                  opener.location = '/catalog'; window.close();
                })</script>""")
            self.wfile.write(paint_signal())
            return
        if self.server.mode == "restricted":
            self.wfile.write(b"<title>Unusual Traffic Detected (Error 418)</title><main>Try again later</main>")
            return
        if self.server.mode == "empty":
            self.wfile.write(b"<html><body></body></html>")
            return
        if self.server.mode == "login":
            self.wfile.write(b"<title>Sign in</title><form><input type=password><button>Log in</button></form>")
            return
        if BACKGROUND:
            self.wfile.write(b"""<button style="position:absolute;left:0;top:0;width:180px;height:70px"
               onclick="window.open('/record')">Record</button>""")
        self.wfile.write(b"""<title>Ocean research</title>
            <article><h1>Marine archives</h1>Observed tidal cycles in coastal wetlands.</article>
            <aside><a href='/login'>Sign in</a><form><input type=password><button>Log in</button></form></aside>""")


def visit(home, server):
    entry = f"http://entry.test:{server.server_port}/entry"
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=entry.replace("entry.test", "127.0.0.1"))
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        result = subprocess.run([cli, "access", *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=20)
        assert "hidden-sample" not in result.stdout + result.stderr
        assert result.returncode == 0, result.stderr
        diagnostics = [json.loads(line) for line in result.stderr.splitlines()]
        if args[0] == "prepare":
            assert any(d["level"] == "info" and d["code"] == ("intervention_required" if "--background" in args else "preparing")
                       and d["service_id"] == args[1] for d in diagnostics), diagnostics
        report = json.loads(result.stdout)
        if args[0] == "prepare" and report["latest"]["outcome"] == "Failed":
            assert any(d["code"] == "prepare_failed" and d["service_id"] == args[1]
                       for d in diagnostics)
        return report

    @contextmanager
    def waiting():
        with subprocess.Popen([cli, "access", "prepare", sid], cwd=home, env=env,
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as work:
            try:
                diagnostics = Queue()

                def read():
                    for line in work.stderr:
                        diagnostics.put(line)
                    diagnostics.put(None)

                threading.Thread(target=read, daemon=True).start()

                def signal(code):
                    while True:
                        line = diagnostics.get(timeout=10)
                        assert line and "hidden-sample" not in line, "notification missing or unsafe"
                        notice = json.loads(line)
                        if notice["code"] == code:
                            assert notice["service_id"] == sid and work.poll() is None
                            return notice

                yield work, signal
            finally:
                if work.poll() is None:
                    work.kill()

    service, = access("add", "--direct", entry)["services"]
    sid = service["id"]
    with desktop(home, env) as ui:
        if BACKGROUND:
            server.mode = "progress"
            ui.step("open")
            wait_for(lambda: ui.view().get("selected") == "Article record")
            state = access("prepare", sid)
            print("ordinary then task", server.paths)
            assert state["latest"]["outcome"] == "Opened", state
            assert server.paths.count("/entry") == server.paths.count("/record") == 2
            assert [p for p in server.paths if p.startswith("/state/")] == ["/state/visible", "/state/hidden"], server.paths
            assert state["latest"]["access"][0] == {"stage":"entry", "route":"direct"}
            assert [e["evidence"] for e in state["latest"]["access"] if e["stage"] == "waiting"] == ["http", "processing"]
            ui.step("first")
            ui.step("close")
            wait_for(lambda: len(ui.view()["tabs"]) == 1)
            server.mode = "article-title"
            article = access("prepare", sid, "--timeout", "4")["latest"]
            assert article["outcome"] == "Opened" and all(e["stage"] != "waiting" for e in article["access"]), article
            server.mode = "restricted"
            restricted = access("prepare", sid, "--timeout", "4")["latest"]
            assert restricted["outcome"] == "Failed" and restricted["access"][-1]["evidence"] == "error", restricted
            server.mode = "busy"
            busy = access("prepare", sid, "--timeout", "6")["latest"]
            assert busy["outcome"] == "Failed" and "403" in busy["error"], busy
            server.mode = "catalog"
            server.paths.clear()
        state = access("prepare" if BACKGROUND else "open", sid)
        print("received", server.paths)
        assert state["presented"] is not BACKGROUND
        assert state["service_id"] == sid
        assert state["prepared"] and state["latest"]["outcome"] == "Opened", state
        assert state["latest"]["target_opened"] and state["latest"]["target_page_id"] == state["page"]["id"]
        assert state["page"]["original_document"] and not state["page"]["occupied"]
        assert server.paths.count("/entry") == server.paths.count("/catalog") == 1
        wait_for(lambda: ui.view()["tabs"] == ["Ocean research"])
        if BACKGROUND:
            ui.step("first")
        wait_for(lambda: ui.view().get("selected") == "Ocean research")
        if BACKGROUND:
            for size in range(2,7):
                ui.step("new")
                wait_for(lambda: len(ui.view()["tabs"]) == size)
            ui.step("first")
            wait_for(lambda: ui.view().get("selected") == "Ocean research")
            ui.step(f"article {state['page']['id']}")
            wait_for(lambda: "容量不足" in ui.view()["reason"])
            assert "/record" not in server.paths and access("status",sid)["page"] == state["page"]
            for size in range(5,0,-1):
                ui.step("close_second")
                wait_for(lambda: len(ui.view()["tabs"]) == size)
            assert not ui.view()["reason"]
            ui.step(f"article {state['page']['id']}")
            wait_for(lambda: ui.view().get("selected") == "Article record")
            assert server.paths.count("/record") == 1 and access("status",sid)["page"] == state["page"]
            ui.step("close")
            wait_for(lambda: ui.view().get("selected") == "Ocean research")
        else:
            ui.screenshot("direct-opened")
        assert "hidden-sample" not in json.dumps(ui.view())
        server.mode = "login"
        with waiting() as (work, signal):
            notice = signal("intervention_required")
            assert "登录" in notice["message"]
            pending = access("status", sid)["latest"]
            request, = pending["interventions"]
            assert not request["presented"] and "document" not in request
            assert request["id"] == notice["request_id"]
            assert request["revision"] == notice["revision"]
            wait_for(lambda: any(sid[:8] in r for r in ui.view()["requests"]))
            assert ui.view()["selected"] == "Ocean research"
            shared = access("prepare", sid, "--background")["latest"]
            assert shared["id"] != pending["id"] and shared["interventions"] == [request]
            ui.step("cancel_request")
            wait_for(lambda: any("所有等待方" in r for r in ui.view()["requests"]))
            assert not access("progress", pending["id"])["latest"]["settled"]
            if not BACKGROUND:
                ui.screenshot("prepare-cancel-all")
            ui.step("cancel_request")
            assert work.wait(timeout=10) == 0
            assert access("wait", shared["id"])["latest"]["outcome"] == "Cancelled"
            cancelled = json.loads(work.stdout.read())
            assert cancelled["latest"]["id"] == pending["id"]
            assert cancelled["latest"]["outcome"] == "Cancelled", cancelled
            assert cancelled["last_success"] == state["latest"]
            wait_for(lambda: not ui.view()["requests"])
        for mode in ("empty", "error"):
            server.mode = mode
            failed = access("prepare", sid)
            assert failed["latest"]["outcome"] == "Failed", failed
            if mode == "error":
                assert "403" in failed["latest"]["error"], failed
            assert failed["last_success"] == state["latest"] and failed["prepared"]
            assert failed["page"] == state["page"]
            assert ui.view()["tabs"] == ["Ocean research"]
        assert access("status", sid) == failed
        before = server.paths.count("/catalog")
        ui.step("reload")
        wait_for(lambda: server.paths.count("/catalog") > before)
        wait_for(lambda: "403" in (access("status", sid)["page"]["error"] or ""))
        server.mode = "catalog"
        refreshed = access("status", sid)
        assert refreshed["page"]["original_document"] is False
        assert refreshed["latest"] == failed["latest"] and refreshed["last_success"] == state["latest"]
        ui.step("close")
        wait_for(lambda: access("status", sid)["page"] is None)
        closed = access("status", sid)
        assert closed["prepared"] and closed["latest"] == failed["latest"]
        ui.step("access")
        wait_for(lambda: "服务页已关闭" in ui.view()["access"])
        assert "最近准备失败" in ui.view()["access"] and "本会话已准备" in ui.view()["access"]
        ui.step("prepare-service")
        wait_for(lambda: "目标已打开" in ui.view()["access"])
        replaced = access("status", sid)
        assert replaced["page"]["id"] != state["page"]["id"] and replaced["page"]["original_document"]
        ui.step("prepare-service")
        wait_for(lambda: access("status", sid)["latest"]["id"] != replaced["latest"]["id"])
        wait_for(lambda: access("status", sid)["latest"]["outcome"] == "Opened")
        current = access("status", sid)
        assert current["page"]["id"] != replaced["page"]["id"]
        wait_for(lambda: len(ui.view()["tabs"]) == 1)
        if not BACKGROUND:
            wait_for(lambda: "目标已打开" in ui.view()["access"])
            ui.screenshot("direct-status")
            count = server.paths.count("/entry")
            ui.step("open-service")
            wait_for(lambda: not ui.view()["access"] and ui.view().get("selected") == "Ocean research")
            assert access("open", sid) == dict(current, presented=True) and server.paths.count("/entry") == count
            ui.step("close")
            wait_for(lambda: access("status", sid)["page"] is None)
            reopened = access("open", sid)
            assert reopened["page"]["id"] != current["page"]["id"]
            assert server.paths.count("/entry") == count + 1
            wait_for(lambda: ui.view().get("selected") == "Ocean research")
            ui.screenshot("direct-reopened")
        before = server.paths.count("/entry")
        with subprocess.Popen([CALLER, "--ignored", "--exact", "use_prepared_service", "--nocapture"],
                              env=env, cwd=home, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as work:
            try:
                target, = milestone(work, "held")
                held = access("status", sid)
                assert held["page"]["occupied"] and int(target) == held["page"]["id"]
                blocked = subprocess.run([cli, "access", "remove", sid, "--revision", service["revision"]],
                                         cwd=home, env=env, text=True, capture_output=True, timeout=10)
                assert blocked.returncode == 1 and not blocked.stdout
                problem = json.loads(blocked.stderr)
                assert problem["code"] == "access_conflict" and sid in problem["message"]
                assert access("status", sid) == held
                if not BACKGROUND:
                    assert access("open", sid)["presented"]
                    wait_for(lambda: "仅可查看" in ui.view()["reason"])
                    ui.screenshot("direct-occupied")
                refused = access("prepare", sid)
                assert refused["latest"]["outcome"] == "Failed" and refused["page"] == held["page"]
                assert server.paths.count("/entry") == before
                print(work.communicate("\n", timeout=10)[0])
                assert work.returncode == 0
            finally:
                if work.poll() is None:
                    work.kill()
        if BACKGROUND:
            before = len(server.paths)
            server.mode = "dynamic"
            with waiting() as (work, signal):
                notice = signal("intervention_required")
                attempt = notice["attempt_id"]
                pending = access("progress", attempt)["latest"]
                assert pending == access("status", sid)["latest"]
                assert pending["access"][0] == {"stage":"entry", "route":"direct"}
                assert {"stage":"waiting", "evidence":"http", "status":403} in pending["access"]
                assert {"stage":"intervention", "evidence":"challenge_page", "status":403} in pending["access"]
                server.mode = "catalog"
                server.approved.set()
                assert work.wait(timeout=10) == 0
                done = json.loads(work.stdout.read())["latest"]
                assert done["outcome"] == "Opened" and done["id"] == attempt
                assert done == access("status", sid)["last_success"]
                assert done["access"][:len(pending["access"])] == pending["access"]
                assert {"stage":"document_replaced"} in done["access"], done
                assert server.paths[before:].count("/entry") == 1 and server.paths[before:].count("/catalog") == 2
        server.mode = "challenge"
        before = server.paths.count("/entry")
        with waiting() as (work, signal):
            notice = signal("intervention_required")
            pending = access("status", sid)["latest"]
            request, = pending["interventions"]
            assert request["id"] == notice["request_id"] and "验证" in notice["message"]
            target = request["page"]["id"]
            if BACKGROUND:
                # Same address, new document before any presentation.
                server.mode = "catalog"
                ui.step(f"swap {target}")
            else:
                ui.step("access")
                wait_for(lambda: bool(ui.view()["access"]))
                ack = access("present", sid, request["id"], request["revision"])
                assert ack["request_id"] == request["id"]
                presented = signal("intervention_presented")
                wait_for(lambda: not ui.view()["access"] and ui.view().get("selected") == "任务 · Verify you are human")
                assert "hidden-sample" not in json.dumps(ui.view())
                access("review", sid, request["id"], presented["revision"])
                assert "未通过" in signal("intervention_feedback")["message"]
                wait_for(lambda: "未通过" in ui.view()["requests"][0])
                wait_for_button(ui, server, target, "/catalog")
                ui.screenshot("prepare-intervention")
                ui.step(f"article {target}")
                wait_for(lambda: "/approval" in server.paths and "/painted/confirm" in server.paths)
                wait_for(lambda: ui.view().get("selected") == "任务 · Archive verification")
                assert work.poll() is None
                ui.screenshot("prepare-intervention-popup")
                server.mode = "catalog"
                server.approved.set()
            assert work.wait(timeout=10) == 0
            result = work.stdout.read()
            assert "hidden-sample" not in result
            resumed = json.loads(result)["latest"]
            assert resumed["id"] == pending["id"] and resumed["outcome"] == "Opened", resumed
            assert resumed["target_page_id"] == target and server.paths.count("/entry") == before + 1
            wait_for(lambda: not ui.view()["requests"])
            late = subprocess.run([cli, "access", "review", sid, request["id"], request["revision"]],
                                  cwd=home, env=env, capture_output=True, text=True, timeout=10)
            assert late.returncode == 1 and not late.stdout and json.loads(late.stderr)["code"] == "access_conflict"
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Service) as fixture, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    fixture.paths = []
    fixture.mode = "catalog"
    fixture.approved = threading.Event()
    threading.Thread(target=fixture.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), fixture)
    finally:
        fixture.shutdown()
print("PASS", EVIDENCE)
