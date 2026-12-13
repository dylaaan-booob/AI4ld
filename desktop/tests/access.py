"""Exercise desktop access settings without navigating to an institution or service."""
import json
import subprocess
import tempfile
from pathlib import Path

from browser import BACKGROUND, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for


def visit(home):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL="http://127.0.0.1:1/unused")
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        return json.loads(subprocess.check_output([cli, "access", *args], cwd=home, env=env))

    with desktop(home, env) as ui:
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
        if not BACKGROUND:
            ui.screenshot("access-settings")
        ui.step("remove-service")
        ui.step("delete-service")
        wait_for(lambda: not access("show")["services"])
        assert not ui.view()["tabs"]
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


with tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
    visit(Path(folder))
print("PASS", EVIDENCE)
