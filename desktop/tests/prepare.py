"""Prepare a configured Direct entry through the CLI and trusted settings panel."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit

from task import milestone
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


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
        self.send_response(403 if self.server.mode == "error" else 200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if self.server.mode == "empty":
            self.wfile.write(b"<html><body></body></html>")
            return
        if self.server.mode == "login":
            self.wfile.write(b"<title>Sign in</title><form><input type=password><button>Log in</button></form>")
            return
        self.wfile.write(b"<title>Ocean research</title><h1>Marine archives</h1><a href='/login'>Sign in</a>")


def visit(home, server):
    entry = f"http://entry.test:{server.server_port}/entry"
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=entry)
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        result = subprocess.run([cli, "access", *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=20)
        assert "hidden-sample" not in result.stdout + result.stderr
        assert result.returncode == 0, result.stderr
        diagnostics = [json.loads(line) for line in result.stderr.splitlines()]
        if args[0] == "prepare":
            assert any(d["level"] == "info" and d["code"] == "preparing"
                       and d["service_id"] == args[1] for d in diagnostics), diagnostics
        report = json.loads(result.stdout)
        if args[0] == "prepare" and report["latest"]["outcome"] == "Failed":
            assert any(d["code"] == "prepare_failed" and d["service_id"] == args[1]
                       for d in diagnostics)
        return report

    service, = access("add", "--direct", entry)["services"]
    sid = service["id"]
    with desktop(home, env) as ui:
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
        if not BACKGROUND:
            ui.screenshot("direct-opened")
        assert "hidden-sample" not in json.dumps(ui.view())
        for mode in ("login", "empty", "error"):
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
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Service) as fixture, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    fixture.paths = []
    fixture.mode = "catalog"
    threading.Thread(target=fixture.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), fixture)
    finally:
        fixture.shutdown()
print("PASS", EVIDENCE)
