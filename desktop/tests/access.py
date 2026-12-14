"""Exercise desktop settings, with a single synthetic loopback service."""
from contextlib import ExitStack
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import threading
import json
import subprocess
import tempfile
from pathlib import Path

from session import research
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


class Journal(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"<title>Journal</title><main>Journal archive</main>")


def visit(home, site):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_SAMPLE_SHARED_JOURNAL="1", AI4LD_TEST_URL=f"http://127.0.0.1:{site.server_port}/unused")
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        return json.loads(subprocess.check_output([cli, "access", *args], cwd=home, env=env))

    def discover(ui, empty=False):
        # Wait for the previous ordinary CLI runtime to exit before the
        # desktop-test build cold-starts its controlled execution service.
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        journal = dict(componentType="JournalInstance", uuid="journal", name="Nature",
                       identifiers=[dict(namespace="issn", value="0028-0836"),
                                    dict(namespace="eissn", value="1476-4687")])
        tipp = dict(componentType="TitleInstancePackagePlatform", uuid="tipp", status="Current",
                    hostPlatformUuid="platform", hostPlatformName="Nature Portfolio",
                    tippPackageUuid="package", tippPackageName="Journal archive", tippTitleUuid="journal")
        platform = dict(componentType="Platform", uuid="platform", name="Nature Portfolio",
                        primaryUrl="https://www.nature.com")
        for index, row in enumerate([journal, journal, tipp, platform]):
            (home / f"response-{index}.json").write_text(json.dumps(dict(
                result="OK", count=0 if empty else 1, max=100, offset=0, records=[] if empty else [row])))
        ui.step("discover")
        wait_for(lambda: "正在查询" in ui.view()["access"])

    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    # Research setup excludes browser startup until its offline selection settles.
    with ExitStack() as app:
        with research(home, env, CALLER) as check:
            ui = app.enter_context(desktop(home, env))
            assert ui.view().get("setting") == "机构访问"
            def sees(text):
                try:
                    wait_for(lambda: text in ui.view()["access"])
                except AssertionError:
                    print("Expected", text, "in", ui.view()["access"])
                    raise

            ui.step("access")
            sees("选择机构")
            ui.step("choose-school")
            ui.step("find-school")
            sees("https://idp.xmu.edu.cn/idp/shibboleth")
            ui.step("save-school")
            wait_for(lambda: access("show").get("idp_entity_id") == "https://idp.xmu.edu.cn/idp/shibboleth")
            ui.step("new-service")
            ui.step("find-wos")
            sees("Web of Science · Portal")
            ui.step("find-product")
            sees("维普中文期刊服务平台")
            if not BACKGROUND:
                ui.screenshot("access-product")
            ui.step("save-service")
            wait_for(lambda: len(access("show")["services"]) == 1)
            service, = access("show")["services"]
            assert service["entry"]["production"] == "维普中文期刊服务平台"
            ui.step("new-service")
            ui.step("find-product")
            sees("维普中文期刊服务平台")
            ui.step("save-service")
            sees("该产品已有访问服务")
            assert access("show")["services"] == [service]
            ui.step("refresh-access")
            ui.step("edit-service")
            access("update", service["id"], "--revision", service["revision"],
                   "--direct", "https://library.example/books")
            ui.step("save-service")
            sees("服务已变更")
            ui.step("refresh-access")
            sees("https://library.example/books")
            sees("来源默认服务")
            ui.step("new-mapping")
            ui.step("enter-journal")
            sees("查询 GOKB")
            ui.step("choose-existing")
            ui.step("save-mapping")
            wait_for(lambda: len(access("show")["mappings"]) == 1)
            mapping, = access("show")["mappings"]
            assert mapping["service_id"] == service["id"]
            assert set(mapping["source"]["issns"]) == {"0028-0836", "1476-4687"}
            sees("0028-0836")
            ui.step("enter-paper")
            ui.step("resolve-paper")
            sees("默认服务 · https://library.example/books")
            assert access("resolve","10.1234/example")[0]["default_service_id"] == service["id"]
            check("mapped")
            if not BACKGROUND:
                ui.screenshot("access-settings")
            ui.step("remove-service")
            sees("一并解除")
            ui.step("delete-service")
            wait_for(lambda: not access("show")["services"])
            assert not access("show")["mappings"]
            check("removed")

        service, = access("add", "--direct", "https://example.org/reading")["services"]
        ui.step("refresh-access")
        sees("https://example.org/reading")
        ui.step("new-mapping")
        ui.step("enter-journal")
        discover(ui)
        ui.step("choose-existing")
        sees("唯一可靠匹配")
        ui.step("expand-evidence")
        sees("Journal archive")
        sees("nature.com")
        assert ui.view()["mappingChoice"] == service["id"]
        assert not access("show")["mappings"]
        access("remove", service["id"], "--revision", service["revision"])
        ui.step("refresh-access")
        sees("来源默认服务")
        ui.step("new-mapping")
        ui.step("enter-journal")
        discover(ui)
        sees("唯一可靠匹配")
        assert not access("show")["services"]
        assert "NATURE" in ui.view()["mappingChoice"]
        discover(ui, empty=True)
        sees("未查到期刊")
        assert not ui.view()["mappingChoice"]
        discover(ui)
        sees("唯一可靠匹配")
        assert "NATURE" in ui.view()["mappingChoice"]
        if not BACKGROUND:
            ui.screenshot("access-discovery")
        ui.step("save-mapping")
        wait_for(lambda: len(access("show")["mappings"]) == 1)
        saved = access("show")
        assert saved["services"][0]["entry"]["production"] == "NATURE"
        assert saved["mappings"][0]["service_id"] == saved["services"][0]["id"]
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        assert not ui.view()["tabs"]
        ids = []
        for index, source in enumerate(("S7407053284", "S7407061930")):
            url = f"http://entry.test:{site.server_port}/choice/{index}"
            sid = access("add", "--direct", url)["services"][-1]["id"]
            ids.append(sid)
            access("map", sid, "--issn", "2698-6752", "--source-id", source)
        before = access("show")
        assert access("resolve", "10.1234/shared")[0]["service_ids"] == ids
        ui.step("refresh-access")
        sees("/choice/1")
        ui.step("shared-paper")
        ui.step("resolve-paper")
        sees("请选择本次访问服务")
        ui.step("choose-paper-service")
        ui.step("prepare-paper-service")
        wait_for(lambda: access("status", ids[1])["prepared"])
        assert site.paths.count("/choice/1") == 1 and "/choice/0" not in site.paths
        assert access("show") == before
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder, ThreadingHTTPServer(("127.0.0.1",0), Journal) as site:
    site.paths = []
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(folder), site)
    finally:
        site.shutdown()
print("PASS", EVIDENCE)
