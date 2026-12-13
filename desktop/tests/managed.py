"""Cross-process Prepare, observed through the real CLI and the hidden desktop UI."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from urllib.parse import urlsplit
import subprocess
import signal
import select
import tempfile
import threading

from task import milestone
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


class Service(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if urlsplit(self.path).path == "/entry":
            self.server.arrivals.append(self.path)
            self.server.release.wait(30)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        try:
            self.wfile.write(b"<title>Test journal</title><h1>Test journal</h1>")
        except OSError:
            pass


def visit(home, server):
    entry = f"http://entry.test:{server.server_port}/entry"
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=entry, AI4LD_TEST_DELAY_CLOSE="1")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = [DESKTOP.parent / "target/debug/ai4ld", "access"]

    def access(*args, failure=None):
        result = subprocess.run([*cli, *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=15)
        diagnostics = [json.loads(line) for line in result.stderr.splitlines()]
        print(args[0], result.stdout.strip(), diagnostics)
        if failure:
            assert result.returncode == 1 and not result.stdout and diagnostics[-1]["code"] == failure
            return diagnostics[-1]
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    service, = access("add", "--direct", entry)["services"]
    sid = service["id"]
    with desktop(home, env) as ui:
        submitted = access("prepare", sid, "--background")
        attempt = submitted["latest"]["id"]
        assert not submitted["latest"]["settled"]
        wait_for(lambda: len(server.arrivals) == 1)
        assert access("progress", attempt)["latest"]["outcome"] == "Preparing"
        update = ["update", sid, "--revision", service["revision"], "--direct", entry + "?v=2"]
        problem = access(*update, failure="access_conflict")
        assert attempt in problem["message"] and sid in problem["message"]
        ui.step("access")
        wait_for(lambda: "正在准备" in ui.view()["access"])
        if not BACKGROUND:
            ui.screenshot("managed-progress")
        ui.step("access")
        server.release.set()
        opened = access("wait", attempt)
        assert opened["latest"]["settled"] and opened["latest"]["outcome"] == "Opened"
        assert opened == access("status", sid)
        assert len(server.arrivals) == 1
        access("map", sid, "--conference", "S13")
        access("institution", "https://idp.xmu.edu.cn/idp/shibboleth")
        assert opened == access("status", sid)
        access(*update)
        wait_for(lambda: not ui.view()["tabs"])
        changed = access("status", sid)
        assert not changed["prepared"] and not changed["latest"] and not changed["page"]
        server.release.clear()
        ui.step("access")
        wait_for(lambda: "准备" in ui.view()["access"])
        ui.step("prepare-service")
        wait_for(lambda: len(server.arrivals) == 2)
        gui_call = access("status", sid)["latest"]["id"]
        wait_for(lambda: gui_call[:8] in ui.view()["access"])
        submitted = access("prepare", sid, "--background")
        active = submitted["latest"]["id"]
        assert gui_call != active
        ui.step("access")
        wait_for(lambda: not ui.view()["access"])
        ui.step("access")
        wait_for(lambda: gui_call[:8] in ui.view()["access"])
        ui.step("cancel-prepare")
        wait_for(lambda: access("progress", gui_call)["latest"]["outcome"] == "Cancelled")
        assert access("progress", active)["latest"]["outcome"] == "Preparing"
        assert access("progress", attempt)["latest"] == opened["latest"]
        with subprocess.Popen([*cli, "wait", active], cwd=home, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as waiter:
            assert select.select([waiter.stderr], [], [], 5)[0]
            assert json.loads(waiter.stderr.readline())["attempt_id"] == active
            waiter.send_signal(signal.SIGINT)
            output, diagnostics = waiter.communicate(timeout=5)
            assert waiter.returncode == 1 and not output and "已停止等待" in diagnostics
        assert access("progress", active)["latest"]["outcome"] == "Preparing"
        wait_for(lambda: active[:8] in ui.view()["access"] and "取消准备" in ui.view()["access"])
        ui.step("cancel-prepare")
        wait_for(lambda: "正在取消" in ui.view()["access"])
        cancelled = access("progress", active)["latest"]
        assert cancelled["outcome"] == "Cancelling" and not cancelled["settled"]
        ui.step("release_closes")
        server.release.set()
        result = access("wait", active)["latest"]
        assert result["outcome"] == "Cancelled" and result["settled"]
        wait_for(lambda: "已取消" in ui.view()["access"])
        ui.step("access")
        # A synchronous call and a detached caller share one actual navigation.
        server.release.clear()
        with subprocess.Popen([*cli, "prepare", sid], cwd=home, env=env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) as sync:
            assert select.select([sync.stderr], [], [], 5)[0]
            own = json.loads(sync.stderr.readline())["attempt_id"]
            wait_for(lambda: len(server.arrivals) == 3)
            other = access("prepare", sid, "--background")["latest"]["id"]
            assert own != other
            sync.send_signal(signal.SIGINT)
            output, diagnostics = sync.communicate(timeout=5)
            assert sync.returncode == 0 and json.loads(output)["latest"]["outcome"] == "Cancelled"
        assert access("progress", other)["latest"]["outcome"] == "Preparing"
        server.release.set()
        assert access("wait", other)["prepared"]
        assert len(server.arrivals) == 3

        server.release.clear()
        late = access("prepare", sid, "--background", "--timeout", "1")["latest"]["id"]
        wait_for(lambda: len(server.arrivals) == 4)
        wait_for(lambda: access("progress", late)["latest"]["outcome"] == "TimingOut")
        ui.step("release_closes")
        server.release.set()
        assert access("wait", late)["latest"]["outcome"] == "TimedOut"

        for count, action in [(5, "clear"), (6, "reset")]:
            server.release.clear()
            item = access("prepare", sid, "--background")["latest"]["id"]
            wait_for(lambda: len(server.arrivals) == count)
            ui.step(action)
            wait_for(lambda: item[:8] in ui.view()["prompt"] and "服务准备" in ui.view()["prompt"])
            if not BACKGROUND:
                ui.screenshot("managed-" + action)
            ui.step("confirm")
            wait_for(lambda: "等待浏览器" in ui.view()["prompt"])
            access("prepare", sid, "--background", failure="access_conflict")
            assert not access("progress", item)["latest"]["settled"]
            assert ui.app.poll() is None
            ui.step("release_closes")
            server.release.set()
            if action == "clear":
                wait_for(lambda: not ui.view()["prompt"])
                assert access("wait", item)["latest"]["outcome"] == "Cancelled"
                clean = access("status", sid)
                assert not clean["prepared"] and not clean["page"] and not clean["latest"]
            else:
                assert ui.app.wait(timeout=10) == 0

    with desktop(home, env) as ui:
        assert not access("status", sid)["prepared"]
        server.release.clear()
        lost = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: len(server.arrivals) == 7)
        ui.app.kill()
        ui.app.wait(timeout=10)
        server.release.set()
    with desktop(home, env) as ui:
        failure = access("wait", lost, failure="runtime_error")
        assert "无法确认" in failure["message"]
        assert not access("status", sid)["latest"] and len(server.arrivals) == 7
        access("map", sid, "--issn", "0028-0836")
        server.release.clear()
        with subprocess.Popen([CALLER, "--ignored", "--exact", "concurrent_record_recovery", "--nocapture"],
                              cwd=home, env=env, text=True, stdout=subprocess.PIPE) as readers:
            try:
                left, = milestone(readers, "joined")
                right, = milestone(readers, "joined")
                wait_for(lambda: len(server.arrivals) == 8)
                explicit = access("prepare", sid, "--background")["latest"]["id"]
                assert len({left, right, explicit}) == 3
                server.release.set()
                result = access("wait", explicit)
                assert result["latest"]["outcome"] == "Opened"
                generation, = milestone(readers, "resumed")
                assert readers.wait(timeout=10) == 0
                assert len(server.arrivals) == 8 and result["page"]["generation"] == json.loads(generation)
                for call in [left, right]:
                    assert access("progress", call)["latest"]["target_page_id"] == result["page"]["id"]
            finally:
                if readers.poll() is None:
                    readers.kill()
        fresh = access("prepare", sid)
        assert len(server.arrivals) == 9 and fresh["page"]["generation"] != result["page"]["generation"]
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Service) as fixture, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    fixture.release = threading.Event()
    fixture.arrivals = []
    threading.Thread(target=fixture.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), fixture)
    finally:
        fixture.release.set()
        fixture.shutdown()
print("PASS", EVIDENCE)
