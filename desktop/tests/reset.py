"""Use only the isolated desktop-test host and loopback browser fixture."""
from browser import (TEMP_ROOT, BACKGROUND, EVIDENCE, desktop, wait_for, window_id,
                     CALLER, Fixture, STORAGE, helpers, alive)
from session import research
from task import milestone
import subprocess
from http.server import ThreadingHTTPServer
from pathlib import Path
from queue import Queue
import tempfile
import threading


class Profile(Fixture):
    def do_GET(self):
        if self.path == "/slow":
            self.server.slow.set()
            self.connection.settimeout(20)
            if not self.connection.recv(1):
                self.server.closed.set()
            return
        if self.path == "/paper":
            self.server.cookies.append(self.headers.get("Cookie"))
            self.send_response(200)
            self.send_header("Set-Cookie", "paper=retained; Max-Age=3600; Path=/; HttpOnly")
            self.send_header("Set-Cookie", "session=short; Path=/; HttpOnly")
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            # Observe preemptive HTTP auth on requests with no explicit credentials,
            # then seed a synthetic challenge and check a fresh request as a control.
            self.wfile.write(("<title>Reading</title><script>" + STORAGE + """
            fetch('/gate/before').then(() => {
              const xhr = new XMLHttpRequest();
              xhr.open('GET', '/gate/seed', true, 'sample', 'local');
              xhr.onload = () => fetch('/gate/after');
              xhr.send();
            });
            </script>""").encode())
            return
        if self.path.startswith("/gate/"):
            authenticated = "Authorization" in self.headers
            if self.path == "/gate/seed" and not authenticated:
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="loopback"')
                self.end_headers()
                return
            if self.path != "/gate/seed":
                self.server.auth.put((self.path, authenticated))
        super().do_GET()


def read(ui, server, cookie, prior, requests, auth):
    assert not ui.view()["tabs"] and not ui.view()["requests"]
    ui.step("open")
    context = ui.event()
    assert context.startswith("isolated contexts ")
    wait_for(lambda: ui.view().get("selected") == "Reading")
    storage = server.storage.get(timeout=5)
    before, after = server.auth.get(timeout=5), server.auth.get(timeout=5)
    print("storage", storage, "asset requests", server.paths.count("/asset"), "auth", before, after)
    assert server.cookies[-1] == cookie, server.cookies
    assert storage == f"/storage/paper/{prior}/undefined/shared"
    assert server.paths.count("/asset") == requests
    assert before == ("/gate/before", auth) and after == ("/gate/after", True)
    return context.split()[-1]


def preview(ui):
    before = ui.view()
    ui.step("reset")
    wait_for(lambda: "完整重置" in ui.view()["prompt"])
    prompt = ui.view()["prompt"]
    for text in ["1 个页面", "网站数据", "认证缓存", "保留", "机构凭据", "退出"]:
        assert text in prompt, prompt
    assert ui.view()["buttonsVisible"]
    if BACKGROUND:
        assert window_id(ui.app.pid) is None
    else:
        ui.screenshot("reset-preview")
    ui.step("keep")
    wait_for(lambda: not ui.view()["prompt"])
    assert ui.view() == before


def visit(home, server, env, check, work):
    app = home / "Library/Application Support/AI4ld"
    profile = app / "Chromium/Literature"
    config = app / "config.toml"
    if not config.exists():
        config.write_text(f'research_dir = "{home}/Research"\n')
    saved = config.read_bytes()
    other = app / "Chromium/Other/marker"
    other.parent.mkdir(parents=True)
    other.write_text("unrelated")
    with desktop(home, env) as ui:
        first = read(ui, server, None, "undefined", 1, False)
        preview(ui)
        ui.step("clear")
        wait_for(lambda: "清理会话" in ui.view()["prompt"])
        ui.step("confirm")
        assert ui.event() == "closed " + first
        wait_for(lambda: not ui.view()["prompt"])
        read(ui, server, "paper=retained; session=short", "seen", 1, True)
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0

    with desktop(home, env) as ui:
        page = read(ui, server, "paper=retained", "seen", 1, False)
        ui.step("reset")
        wait_for(lambda: "完整重置" in ui.view()["prompt"])
        assert milestone(work, "sample") == ["start"]
        # Start work after the preview. A stale confirmation must have no effects.
        print("", file=work.stdin, flush=True)
        state, *ids = milestone(work, "sample")
        assert state == "occupied" and server.slow.wait(3)
        wait_for(lambda: "/popup" in server.paths)
        ui.step("confirm")
        wait_for(lambda: "已变化" in ui.view()["prompt"])
        prompt = ui.view()["prompt"]
        print(prompt)
        for text in ["4 个页面", "1 个服务页", "2 项任务", "1 项 GET", "一并取消", "完整重置", "新增"]:
            assert text in prompt, prompt
        assert not server.closed.is_set() and ui.view()["buttonsVisible"]
        if not BACKGROUND:
            ui.screenshot("reset-changed")
        print("", file=work.stdin, flush=True)
        assert milestone(work, "sample") == ["confirm"]
        observed = helpers(ui.app.pid)
        marker = profile / "marker"
        marker.touch()
        ui.step("confirm")
        print("", file=work.stdin, flush=True)
        assert milestone(work, "sample") == ["cancelled"]
        assert server.closed.wait(2)
        assert "正在完整重置" in ui.view()["prompt"]
        assert marker.exists()
        if BACKGROUND:
            assert window_id(ui.app.pid) is None
        ui.step("release_closes")
        assert ui.app.wait(timeout=10) == 0
        assert sorted(ui.remaining_events()) == sorted("closed " + i for i in [page, *ids])
        assert not profile.exists() and other.read_text() == "unrelated"
        assert config.read_bytes() == saved
        check("reset")
        assert not (home / ".ai4ld/browser.sock").exists()
        wait_for(lambda: not any(map(alive, observed)))
    with desktop(home, env) as ui:
        print(work.communicate("\n", timeout=10)[0])
        assert work.returncode == 0
        check("restarted")
        read(ui, server, None, "undefined", 2, False)
        ui.step("reset")
        wait_for(lambda: "完整重置" in ui.view()["prompt"])
        # Another directory replaced the profile after the preview.
        profile.rename(profile.with_name("original"))
        profile.mkdir()
        other = profile / "unrelated"
        other.write_text("untouched")
        ui.step("confirm")
        assert ui.app.wait(timeout=10) == 1
        assert other.read_text() == "untouched"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="reset-", dir=TEMP_ROOT) as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Profile) as http:
        http.paths, http.cookies = [], []
        http.slow, http.closed = threading.Event(), threading.Event()
        http.storage, http.auth = Queue(), Queue()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            home = Path(home)
            env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
                       AI4LD_TEST_DELAY_CLOSE="1", AI4LD_TEST_URL=f"http://127.0.0.1:{http.server_port}/paper")
            (home / "AI4LD_DESKTOP_SAMPLE").touch()
            args = [CALLER, "--ignored", "--exact", "capacity::reset_profile", "--nocapture"]
            with research(home, env, CALLER) as check, subprocess.Popen(
                    args, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as work:
                try:
                    visit(home, http, env, check, work)
                finally:
                    if work.poll() is None:
                        work.kill()
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
