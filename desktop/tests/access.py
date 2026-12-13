"""Exercise desktop access settings without navigating to an institution or service."""
import json
import subprocess
import tempfile
from pathlib import Path

from session import research
from browser import BACKGROUND, CALLER, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


def visit(home):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL="http://127.0.0.1:1/unused")
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        return json.loads(subprocess.check_output([cli, "access", *args], cwd=home, env=env))

    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with research(home, env, CALLER) as check, desktop(home, env) as ui:
        assert ui.view().get("setting") == "机构访问"
        ui.step("access")

        def sees(text):
            wait_for(lambda: text in ui.view()["access"])

        sees("选择机构")
        ui.step("choose-school")
        ui.step("find-school")
        sees("https://idp.xmu.edu.cn/idp/shibboleth")
        ui.step("save-school")
        wait_for(lambda: access("show").get("idp_entity_id") == "https://idp.xmu.edu.cn/idp/shibboleth")
        ui.step("new-service")
        ui.step("find-product")
        sees("维普中文期刊服务平台")
        if not BACKGROUND:
            ui.screenshot("access-product")
        ui.step("save-service")
        wait_for(lambda: len(access("show")["services"]) == 1)
        service, = access("show")["services"]
        assert service["entry"]["production"] == "维普中文期刊服务平台"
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
        assert not ui.view()["tabs"]
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    visit(Path(folder))
print("PASS", EVIDENCE)
