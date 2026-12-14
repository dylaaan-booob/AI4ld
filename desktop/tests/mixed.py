"""Shared school login across batches, with loopback entry and target hosts."""
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit

import portal
from task import milestone
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


class Site(portal.Site):
    def do_GET(self):
        path = urlsplit(self.path).path
        if path in ("/", "/saml/login", "/Shibboleth.sso/Login", portal.PORTAL, "/apps/menu"):
            print("received", path, time.time_ns())
        if self.path == portal.PRESELECT or path == "/wxds":
            return super().do_GET()
        if path.startswith("/resource/") or path.startswith("/login/"):
            if path == portal.PORTAL:
                self.server.entries.append("Portal")
            return super().do_GET()
        if path == "/":
            self.server.entries.append("INCITES")
            self.server.release.wait(20)
            if self.server.mode == "filter":
                self.send_response(429)
                self.send_header("Retry-After", "2")
                self.server.cooling = time.time()
            else:
                self.send_response(302)
                self.send_header("Location", f"http://localhost:{self.server.server_port}/journal")
        elif path in ("/saml/login", "/Shibboleth.sso/Login", "/apps/menu"):
            if path == "/saml/login":
                self.server.entries.append("NATURE")
                self.server.nature = time.time()
            elif path == "/Shibboleth.sso/Login":
                self.server.entries.append("Statista")
                self.server.slow.wait(20)
            else:
                self.server.entries.append("Gale")
            self.send_response(302)
            self.send_header("Location", f"http://localhost:{self.server.server_port}/journal")
        else:
            self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b"<title>Articles</title><main>Research</main>")


def visit(home, server):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="incites.clarivate.com,nature.com,statista.com,link.gale.com,cen.acs.org",
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()

    def access(*args):
        result = subprocess.run([DESKTOP.parent / "target/debug/ai4ld", "access", *args],
                                cwd=home, env=env, text=True, capture_output=True, timeout=15)
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    school = access("institution", "https://idp.xmu.edu.cn/idp/shibboleth")
    incites = access("add", "--carsi", "INCITES 数据库")["services"][-1]["id"]
    nature = access("add", "--carsi", "NATURE")["services"][-1]["id"]
    direct = access("add", "--direct", f"http://entry.test:{server.server_port}/direct")["services"][-1]["id"]
    slow = access("add", "--carsi", "Statista")["services"][-1]["id"]
    expired = access("add", "--carsi", portal.PRODUCT)["services"][-1]["id"]
    gale = access("add", "--carsi", "GALE数据库", "--gale-location-id", "sample",
                  "--institution-revision", school["institution_revision"])["services"][-1]["id"]
    unavailable = access("add", "--carsi", "中国科学院文献情报中心期刊分区表")["services"][-1]["id"]
    with desktop(home, env) as ui:
        # Two user pages leave room for Direct, NATURE and two parallel entries.
        for count in (1, 2):
            ui.step("new")
            wait_for(lambda: len(ui.view()["tabs"]) == count)
        first = access("prepare", unavailable, incites, nature, direct, "--background")
        wait_for(lambda: access("status", direct)["prepared"])
        second = access("prepare", nature, slow, expired, gale, "--background")
        progress = access("progress", first["batch_id"])
        assert "停止运行" in progress["items"][0]["latest"]["error"]
        assert [i["latest"]["outcome"] for i in progress["items"][1:]] == ["Preparing", "Queued", "Opened"], progress
        assert server.entries == ["INCITES"], server.entries
        server.release.set()
        done = access("wait", first["batch_id"])
        assert [i["latest"]["outcome"] for i in done["items"][1:]] == ["Failed", "Opened", "Opened"], done
        assert "429" in done["items"][1]["latest"]["error"]
        assert server.nature - server.cooling >= 1.95
        wait_for(lambda: "Portal" in server.entries)
        wait_for(lambda: all(access("status", sid)["latest"]["settled"] for sid in (gale, expired)))
        items = access("progress", second["batch_id"])["items"]
        assert items[0]["page"] == done["items"][2]["page"]
        assert items[1]["latest"]["outcome"] == "Preparing"
        assert items[2]["latest"]["error"] == "carsi_session_expired", items
        assert items[2]["latest"]["reason"] == items[3]["latest"]["reason"] == "carsi_session_expired"
        assert items[2]["latest"]["dispatched"] and not items[3]["latest"]["dispatched"]
        assert "未发起" in items[3]["latest"]["error"] and "carsi_session_expired" in items[3]["latest"]["error"]
        assert server.entries == ["INCITES", "NATURE", "Statista", "Portal"], server.entries
        server.slow.set()
        final = access("wait", second["batch_id"])
        assert final["settled"] and final["items"][1]["prepared"], final
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0
        events = ui.remaining_events()
        sent = {sid: int(when) for _, sid, when in (e.split() for e in events if e.startswith("carsi-entry "))}
        waits = {sid: int(delay) for _, sid, delay in (e.split() for e in events if e.startswith("carsi-delay "))}
        assert list(sent) == [incites, nature, slow, expired], sent
        assert list(waits) == [slow, expired], waits
        for prev, sid in ((nature, slow), (slow, expired)):
            assert 0 <= waits[sid] <= 10**9
            assert sent[sid] - sent[prev] >= waits[sid]

    # Two downstream callers join the GUI's preparation. Withdrawing the
    # entire GUI batch still leaves both readers waiting for the same page.
    server.mode = "ok"
    server.entries.clear()
    server.release.clear()
    access("map", incites, "--issn", "0028-0836")
    with desktop(home, env) as ui:
        ui.step("access")
        wait_for(lambda: "INCITES" in ui.view()["access"])
        ui.step("choose-mixed")
        wait_for(lambda: "准备所选服务（3）" in ui.view()["access"])
        ui.step("prepare-batch")
        wait_for(lambda: "已打开 1 / 3" in ui.view()["access"])
        assert server.entries == ["INCITES"]
        if not BACKGROUND:
            ui.screenshot("mixed-progress")
        with subprocess.Popen([CALLER, "--ignored", "--exact", "concurrent_record_recovery", "--nocapture"],
                              cwd=home, env=env, text=True, stdout=subprocess.PIPE) as readers:
            try:
                left, = milestone(readers, "joined")
                right, = milestone(readers, "joined")
                ui.step("cancel-batch")
                wait_for(lambda: "已取消" in ui.view()["access"])
                wait_for(lambda: access("status", nature)["latest"]["outcome"] == "Cancelled")
                assert all(access("progress", call)["latest"]["outcome"] == "Preparing" for call in (left, right))
                server.release.set()
                generation, = milestone(readers, "resumed")
                assert readers.wait(timeout=10) == 0
                assert access("status", incites)["page"]["generation"] == json.loads(generation)
                assert server.entries == ["INCITES"]
                assert access("status", direct)["prepared"]
            finally:
                if readers.poll() is None:
                    readers.kill()
        ui.step("access")
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0

    if BACKGROUND:
        with desktop(home, env) as ui:
            # All six retained slots are in use. The first replacement needs
            # both its Portal page and a separate detail page before Visit.
            for count in (1, 2):
                ui.step("new")
                wait_for(lambda: len(ui.view()["tabs"]) == count)
            selected = (expired, incites, nature, slow)
            for sid in selected:
                assert access("prepare", sid)["prepared"]
            wait_for(lambda: len(ui.view()["tabs"]) == 6)
            server.entries.clear()
            server.paths.clear()
            report = access("prepare", *selected, "--timeout", "10")
            assert all(i["latest"]["outcome"] == "Opened" for i in report["items"]), report
            assert server.entries == ["Portal", "INCITES", "NATURE", "Statista"], server.entries
            assert server.paths.count("/click/17") == 1
            ui.step("exit")
            assert ui.app.wait(timeout=10) == 0
        with desktop(home, dict(env, AI4LD_TEST_DELAY_CLOSE="1")) as ui:
            for action in ("clear", "reset"):
                assert access("prepare", nature)["prepared"]
                server.entries.clear()
                server.release.clear()
                batch = access("prepare", incites, nature, "--background")
                wait_for(lambda: server.entries == ["INCITES"])
                assert access("status", nature)["latest"]["outcome"] == "Queued"
                ui.step(action)
                ui.confirm_preparations(batch["items"])
                assert not access("progress", batch["batch_id"])["settled"]
                server.release.set()
                ui.step("release_closes")
                if action == "clear":
                    wait_for(lambda: not ui.view()["prompt"])
                    done = access("wait", batch["batch_id"])
                    assert all(i["latest"]["outcome"] == "Cancelled" for i in done["items"]), done
                    assert not access("status", nature)["prepared"]
                else:
                    assert ui.app.wait(timeout=10) == 0
                assert server.entries == ["INCITES"]
        with desktop(home, env) as ui:
            assert not access("status", nature)["prepared"]
            ui.step("exit")
            assert ui.app.wait(timeout=10) == 0


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    site.mode = "filter"
    site.paths = []
    site.slow = threading.Event()
    site.entries = []
    site.release = threading.Event()
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.release.set()
        site.slow.set()
        site.shutdown()
print("PASS", EVIDENCE)
