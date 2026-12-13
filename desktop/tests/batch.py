"""Loopback Direct services with real retained-page contention."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import select
import signal
import subprocess
import tempfile
import threading

from task import milestone
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


class Service(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path == "/popup":
            self.server.popup = True
        if self.path.startswith("/journal/"):
            index = int(self.path.split("/")[-1])
            self.server.arrivals.append(index)
            print("arrived", index)
            if index == 0:
                self.server.release.wait(30)
        self.send_response(403 if self.path == "/journal/2" and self.server.arrivals.count(2)==1 else 200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        try:
            self.wfile.write(b"<title>Journal</title><h1>Journal archive</h1>")
        except OSError:
            pass


def visit(home, server):
    base = f"http://entry.test:{server.server_port}"
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=base + "/paper")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = [DESKTOP.parent / "target/debug/ai4ld", "access"]

    def access(*args, failure=None):
        result = subprocess.run([*cli, *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=15)
        if failure:
            assert result.returncode == 1 and not result.stdout and json.loads(result.stderr)["code"] == failure
            return json.loads(result.stderr)
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    for index in reversed(range(8)):
        services = access("add", "--direct", f"{base}/journal/{index}")["services"]
    ordered = sorted(services, key=lambda s: s["entry"]["url"])
    ids = [s["id"] for s in ordered]
    with desktop(home, env) as ui:
        for count in [1, 2]:
            ui.step("new")
            wait_for(lambda: len(ui.view()["tabs"]) == count)
        batch = access("prepare", *ids, "--background")
        assert [item["service_id"] for item in batch["items"]] == ids
        assert not batch["settled"]
        wait_for(lambda: len(server.arrivals) >= 5)
        wait_for(lambda: access("status", ids[4])["prepared"])
        progress = access("progress", batch["batch_id"])
        assert [item["latest"]["outcome"] for item in progress["items"]][:5] == [
            "Preparing", "Opened", "Failed", "Opened", "Opened"]
        assert sorted(server.arrivals) == list(range(5))
        queued = progress["items"][-1]["latest"]
        assert queued["outcome"] == "Queued"
        conflict = access("update", ids[-1], "--revision", ordered[-1]["revision"],
                          "--direct", base + "/new", failure="access_conflict")
        assert queued["id"] in conflict["message"]
        with subprocess.Popen([*cli, "wait", batch["batch_id"]], cwd=home, env=env,
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as waiter:
            assert select.select([waiter.stderr], [], [], 5)[0]
            assert json.loads(waiter.stderr.readline())["batch_id"] == batch["batch_id"]
            waiter.send_signal(signal.SIGINT)
            out, err = waiter.communicate(timeout=5)
            assert waiter.returncode == 1 and not out and "已停止等待" in err
        assert not access("progress", batch["batch_id"])["settled"]
        server.release.set()
        result = access("wait", batch["batch_id"])
        print(result)
        assert result["settled"]
        assert [item["latest"]["outcome"] for item in result["items"]] == [
            "Opened", "Opened", "Failed", "Opened", "Opened", "Failed", "Failed", "Failed"]
        assert "403" in result["items"][2]["latest"]["error"]
        for item in result["items"][5:]:
            assert "关闭" in item["latest"]["error"]
        assert sorted(server.arrivals) == list(range(5))
        wait_for(lambda: len(ui.view()["tabs"]) == 6)
        with subprocess.Popen([CALLER, "--ignored", "--exact", "capacity::batch_competition", "--nocapture"],
                              env=dict(env, AI4LD_TEST_HELD=ids[0], AI4LD_TEST_URL=env["AI4LD_TEST_URL"].replace("entry.test", "127.0.0.1")), cwd=home,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as work:
            try:
                assert milestone(work, "sample") == ["occupied"]
                wait_for(lambda: server.popup)
                blocked = access("prepare", ids[0], ids[1], "--background")
                wait_for(lambda: access("status", ids[0])["latest"]["settled"])
                stalled = access("progress", blocked["batch_id"])["items"]
                assert "占用" in stalled[0]["latest"]["error"] and stalled[0]["page"]["occupied"]
                assert stalled[1]["latest"]["outcome"] == "Queued"
                access("cancel", blocked["batch_id"])
                done = access("wait", blocked["batch_id"])
                assert done["settled"] and done["items"][1]["latest"]["outcome"] == "Cancelled"
                assert sorted(server.arrivals) == list(range(5))
                print(work.communicate("\n", timeout=10)[0])
                assert work.returncode == 0
            finally:
                if work.poll() is None:
                    work.kill()
        for remaining in [5, 4]:
            ui.step("first")
            wait_for(lambda: ui.view().get("selected") == "新标签页")
            ui.step("close")
            wait_for(lambda: len(ui.view()["tabs"]) == remaining)
        again = access("retry", batch["batch_id"])
        assert again["settled"] and again["batch_id"] != batch["batch_id"]
        assert [item["service_id"] for item in again["items"]] == [ids[i] for i in [2, 5, 6, 7]]
        assert [item["latest"]["outcome"] for item in again["items"]] == ["Opened", "Opened", "Failed", "Failed"]
        assert server.arrivals[5:] == [2, 5], server.arrivals
        assert access("progress", batch["batch_id"])["items"][2]["latest"]["outcome"] == "Failed"
        ui.step("access")
        wait_for(lambda: "已打开 2 / 4" in ui.view()["access"])
        assert "重试未完成项" in ui.view()["access"]
        if not BACKGROUND:
            ui.screenshot("batch-retry")
        ui.step("retry-batch")
        wait_for(lambda: "已打开 0 / 2" in ui.view()["access"])
        ui.step("choose-batch")
        wait_for(lambda: "准备所选服务（2）" in ui.view()["access"])
        server.release.clear()
        ui.step("prepare-batch")
        wait_for(lambda: len(server.arrivals) == 9)
        assert server.arrivals[7:] == [0, 1]
        wait_for(lambda: "已打开 1 / 2" in ui.view()["access"])
        assert "取消批次" in ui.view()["access"]
        if not BACKGROUND:
            ui.screenshot("batch-progress")
        ui.step("cancel-batch")
        wait_for(lambda: "已取消" in ui.view()["access"])
        server.release.set()
        assert access("status", ids[0])["page"]["id"] == result["items"][0]["page"]["id"]
        assert access("status", ids[1])["page"]["id"] != result["items"][1]["page"]["id"]
        ui.step("access")
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0

    env["AI4LD_TEST_DELAY_CLOSE"] = "1"
    with desktop(home, env) as ui:
        for count in range(1, 6):
            ui.step("new")
            wait_for(lambda: len(ui.view()["tabs"]) == count)
        for mode in ("timeout", "clear"):
            server.release.clear()
            before = len(server.arrivals)
            args = ["--timeout", "2"] if mode == "timeout" else []
            batch = access("prepare", *ids[:3], "--background", *args)
            wait_for(lambda: len(server.arrivals) > before)
            if mode == "clear":
                ui.step("clear")
                wait_for(lambda: "3 项服务准备" in ui.view()["prompt"])
                preview = ui.view()["prompt"]
                assert all(item["latest"]["id"][:8] in preview for item in batch["items"])
                ui.step("confirm")
                wait_for(lambda: "等待浏览器" in ui.view()["prompt"])
            phase = "TimingOut" if mode == "timeout" else "Cancelling"
            wait_for(lambda: access("progress", batch["batch_id"])["items"][0]["latest"]["outcome"] == phase)
            assert not access("progress", batch["batch_id"])["settled"]
            assert server.arrivals[before:] == [0]
            server.release.set()
            ui.step("release_closes")
            result = access("wait", batch["batch_id"])
            expected = "TimedOut" if mode == "timeout" else "Cancelled"
            assert result["settled"] and all(i["latest"]["outcome"] == expected for i in result["items"]), result
            assert server.arrivals[before:] == [0]
        wait_for(lambda: not ui.view()["prompt"])
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Service) as fixture, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    fixture.release = threading.Event()
    fixture.arrivals = []
    fixture.popup = False
    threading.Thread(target=fixture.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), fixture)
    finally:
        fixture.release.set()
        fixture.shutdown()
print("PASS", EVIDENCE)
