"""Browser Session management. Run with a desktop-test bundle and a local HTTP fixture."""
from browser import probe, TEMP_ROOT, BACKGROUND, CALLER, desktop, DESKTOP, EVIDENCE, helpers, alive, paint_signal
from host import wait_for, visible
from task import Article, milestone
from contextlib import contextmanager
from http.server import ThreadingHTTPServer
from pathlib import Path
import json
import subprocess
import tempfile
import threading


class Sample(Article):
    def do_GET(self):
        if self.path == "/paper":
            self.server.paths.append(self.path)
            self.server.cookies.append(self.headers.get("Cookie"))
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            self.send_header("Set-Cookie", "paper=retained; Max-Age=3600; Path=/")
            self.send_header("Set-Cookie", "session=short; Path=/")
            self.end_headers()
            self.wfile.write(b"""<title>Reading</title>
                <style>body{margin:8%;font:18px system-ui;color:#203034}
                h1{font:42px Georgia}p{color:#126456}</style>
                <p>Field study &nbsp; / &nbsp; 2026</p>
                <h1>Light and the changing seasons</h1>
                <script>
                fetch('/storage/'+localStorage.paper+'/'+sessionStorage.paper);
                localStorage.paper = sessionStorage.paper = "seen";
                </script>""")
            self.wfile.write(paint_signal())
            return
        if self.path.startswith("/storage/"):
            self.server.storage.append(self.path)
        if self.path == "/slow":
            self.server.slow.set()
            self.connection.settimeout(20)
            if not self.connection.recv(1):
                self.server.closed.set()
            return
        super().do_GET()


def clear(home, env, ui, server, caller, users):
    args = [caller, "--ignored", "--exact", "capacity::clear_session", "--nocapture"]
    with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as work:
        try:
            pending, active, waiting = json.loads(milestone(work, "tasks")[0])
            ids = milestone(work, "sample")
            assert ids.pop(0) == "occupied"
            assert server.slow.wait(3) and server.pending.wait(3)
            initial = ui.view()
            assert len(initial["requests"]) == 1 and len(initial["tabs"]) == 10
            ui.step("hide")
            wait_for(lambda: not visible(ui.app.pid))
            ui.step("native_quit")
            wait_for(lambda: visible(ui.app.pid))
            wait_for(lambda: "退出浏览器" in ui.view()["prompt"])

            def check_impact(prompt, waiter):
                print(prompt)
                for task in [pending, active, waiter]:
                    assert task[:8] in prompt and task not in prompt
                for text in ["一并取消", "访问文献", "6 个页面", "页面容量不足", "GET", "127.0.0.1"]:
                    assert text in prompt, prompt
                get = next(line for line in prompt.splitlines() if line.startswith("GET "))
                assert get.endswith("127.0.0.1") and len(get.split()[1]) == 8
                assert "/active" not in prompt and "/slow" not in prompt

            def check_layout():
                assert ui.view()["buttonsVisible"]
                expected = ui.view()["available"]
                print("expected article height", expected)

                def fits():
                    ui.step("height " + users[0])
                    return ui.event() == f"height {users[0]} {expected}"

                wait_for(fits)

            check_impact(ui.view()["prompt"], waiting)
            check_layout()
            ui.screenshot("session-native")
            ui.step("keep")
            wait_for(lambda: not ui.view()["prompt"])
            assert ui.view() == initial
            ui.step("clear")
            wait_for(lambda: "清理会话" in ui.view()["prompt"])
            summary = ui.view()["prompt"]
            for text in ["10 个页面", "1 个服务页", "3 项任务", "1 项待介入", "1 项 GET", "一并取消"]:
                assert text in summary, summary
            check_impact(summary, waiting)
            check_layout()
            ui.screenshot("session-preview")
            ui.step("keep")
            wait_for(lambda: not ui.view()["prompt"])
            assert ui.view() == initial and not server.closed.is_set()
            assert server.paths.count("/paper") == 1
            ui.step("clear")
            wait_for(lambda: ui.view()["prompt"] == summary)
            print("", file=work.stdin, flush=True)
            changed, new = milestone(work, "sample")
            assert changed == "changed"
            replacement = json.loads(new)
            ui.step("confirm")
            wait_for(lambda: "已变化" in ui.view()["prompt"])
            updated = ui.view()["prompt"]
            check_impact(updated, replacement)
            assert waiting[:8] not in updated and "新增" in updated
            check_layout()
            ui.screenshot("session-changed")
            ui.step("narrow")
            wait_for(lambda: ui.view()["width"] == 560)
            check_layout()
            ui.screenshot("session-narrow")
            ui.step("restore")
            wait_for(lambda: ui.view()["width"] == initial["width"])
            check_layout()
            print("", file=work.stdin, flush=True)
            assert milestone(work, "sample") == ["confirm"]
            ui.step("confirm")
            print("", file=work.stdin, flush=True)
            [late] = milestone(work, "draining")
            assert "正在" in ui.view()["prompt"]
            assert server.closed.wait(2)
            ui.screenshot("session-draining")
            server.release.set()
            events = []
            for _ in range(11):
                events.append(ui.event())
                if events[-1] == "late " + late:
                    ui.step("release_closes")
            assert set(events) == {"late " + late, *("closed " + i for i in ids + users)}
            assert events.index("late " + late) < events.index("closed " + late)
            assert "test result: ok." in work.communicate(timeout=10)[0] and work.returncode == 0
            wait_for(lambda: not ui.view()["prompt"])
            state = ui.view()
            assert state["requests"] == state["tabs"] == [] and not state["address"]
            ui.step("open")
            assert ui.event().startswith("isolated contexts ")
            wait_for(lambda: ui.view().get("selected") == "Reading")
            assert ui.view()["address"] == env["AI4LD_TEST_URL"]
            wait_for(lambda: server.paths.count("/painted/paper") == 2)
            ui.screenshot("session-continued")
        finally:
            server.release.set()
            if work.poll() is None:
                work.kill()


def loopback_cli(home, port, *, timeout):
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    (home / "AI4LD_TEST_PROVIDER_PORT").write_text(str(port))
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{port}/unused",
               AI4LD_TEST_PDF_PORT=str(port))
    cli = DESKTOP.parent / "target/debug/ai4ld-loopback"
    profile = ('(version 1)(allow default)(deny network-outbound (remote ip "*:*"))'
               f'(allow network-outbound (remote ip "localhost:{port}"))')

    command = ["/usr/bin/sandbox-exec", "-p", profile, cli]

    def query(*args):
        return json.loads(subprocess.check_output(
            [*command, *args], cwd=home, env=env, timeout=timeout))

    return env, command, query


def offline_cli(home, env):
    # Keep the CLI and its execution service under the ordinary offline IP policy.
    import sys
    sys.path.insert(0, str(DESKTOP.parent / "scripts"))
    from test_env import SANDBOX
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def read(*args):
        return subprocess.check_output([*SANDBOX, cli, *args], cwd=home, env=env,
                                       text=True, timeout=15)

    def query(*args):
        return json.loads(read(*args))

    return read, query


def select_paper(home, env, caller, query):
    session = query("search", "session", "create")["session_id"]
    subprocess.run([caller, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": session}, check=True, timeout=15)
    candidate = query("search", "candidates", session)[0]["candidate_id"]
    (home / "Library/Application Support/AI4ld/private").write_text("blocked")
    # The actual test host starts later. Never launch an installed app during setup.
    guard = home / "Library/Application Support/AI4ld/browser.lock"
    guard.mkdir()
    try:
        selected = query("search", "select", session, candidate)[0]
        paper = selected["paper_id"]
        done = query("completion", "wait", selected["completion_id"])
        assert done["web"]["problem"] == "host_unavailable"
    finally:
        guard.rmdir()
    return session, candidate, paper


@contextmanager
def research(home, env, caller):
    read, query = offline_cli(home, env)
    (home / ".gitconfig").write_text("[user]\n  name = Research\n  email = reader@example.org\n")
    query("project", "create", "study")
    session, candidate, paper = select_paper(home, env, caller, query)
    start = ["-C", "Research/study/main", "run", "start", "--"]
    saved = query(*start, "/bin/echo", "saved")["run_id"]
    query("run", "wait", saved)

    def snapshot():
        records = query("search", "history", session)
        results = query("search", "results", records[0]["search_id"])
        detail = query("search", "candidate", candidate)
        article = query("library", "show", "10.1234/example")
        outcome = query("run", "result", saved)
        assert records[0]["session_id"] == session and len(results) == 1
        assert article["paper_id"] == detail["paper_id"] == paper
        assert outcome["run_id"] == saved and outcome["exit_code"] == 0
        assert read("run", "log", saved, "stdout") == "saved\n"
        return records, results, detail, article, outcome

    before = snapshot()
    script = '''for i in {1..1200}; do
        if [ -e "$HOME/finish" ]; then echo continued; exit 0; fi
        /bin/sleep 0.05
    done
    exit 1'''
    active = query(*start, "/bin/bash", "-c", script)["run_id"]

    def check(stage):
        assert snapshot() == before
        assert query("run", "status", active)["state"] == "running"
        print(stage, "session", session, "paper", paper, "saved", saved, "running", active)

    try:
        check("before")
        yield check
    finally:
        (home / "finish").touch()
        query("run", "wait", active)
        assert query("run", "result", active)["exit_code"] == 0
        assert read("run", "log", active, "stdout") == "continued\n"
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())


def visit(home, server, caller):
    env = dict(AI4LD_TEST_DELAY_CLOSE="1", PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with research(home, env, caller) as check:
        with desktop(home, env) as ui:
            ui.step("open")
            users = [ui.event().split()[-1]]
            wait_for(lambda: ui.view().get("selected") == "Reading")
            wait_for(lambda: "/painted/paper" in server.paths)
            ui.step("new")
            users.append(ui.event().split()[-1])
            wait_for(lambda: ui.view().get("selected") == "新标签页")
            ui.step("first")
            wait_for(lambda: ui.view().get("selected") == "Reading")
            clear(home, env, ui, server, caller, users)
            check("cleared")
            assert server.cookies == [None, "paper=retained; session=short"], server.cookies
            assert server.storage == ["/storage/undefined/undefined", "/storage/seen/undefined"]
            server.slow.clear()
            server.closed.clear()
            args = [caller, "--ignored", "--exact", "capacity::session_restart", "--nocapture"]
            with subprocess.Popen(args, cwd=home, env=env, text=True, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE) as work:
                try:
                    [page] = milestone(work, "sample")[1:]
                    assert server.slow.wait(3)
                    observed = helpers(ui.app.pid)
                    ui.step("quit")
                    wait_for(lambda: "退出浏览器" in ui.view()["prompt"])
                    assert "一并取消" in ui.view()["prompt"]
                    ui.screenshot("session-quit")
                    ui.step("confirm")
                    assert server.closed.wait(2)
                    print("", file=work.stdin, flush=True)
                    assert milestone(work, "sample") == ["cancelled"]
                    ui.step("release_closes")
                    assert ui.app.wait(timeout=10) == 0
                    assert "closed " + page in {ui.event(), ui.event()}
                    assert not (home / ".ai4ld/browser.sock").exists()
                    wait_for(lambda: not any(map(alive, observed)))
                    check("quit")

                    server.slow.clear()
                    with desktop(home, env) as restarted:
                        assert not restarted.view()["tabs"]
                        check("restarted")
                        restarted.step("open")
                        assert restarted.event().startswith("isolated contexts ")
                        wait_for(lambda: len(server.storage) == 3)
                        assert server.cookies[-1] == "paper=retained", server.cookies
                        assert server.storage[-1] == "/storage/seen/undefined"
                        print("cookies", server.cookies, "local/tab storage", server.storage)
                        print("", file=work.stdin, flush=True)
                        assert milestone(work, "sample")[0] == "crash"
                        assert server.slow.wait(3)
                        assert len(restarted.view()["tabs"]) == 2
                        restarted.app.kill()
                        assert restarted.app.wait(timeout=10) == -9
                        check("crashed")
                    with desktop(home, env) as recovered:
                        assert not recovered.view()["tabs"]
                        assert "test result: ok." in work.communicate("\n", timeout=10)[0]
                        assert work.returncode == 0
                        check("recovered")
                        recovered.step("exit")
                        assert recovered.app.wait(timeout=10) == 0
                finally:
                    if work.poll() is None:
                        work.kill()


if __name__ == "__main__":
    assert not BACKGROUND
    probe("window")
    with tempfile.TemporaryDirectory(prefix="session-", dir=TEMP_ROOT) as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Sample) as http:
        http.paths, http.cookies, http.storage = [], [], []
        http.pending, http.release = threading.Event(), threading.Event()
        http.slow, http.closed = threading.Event(), threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, CALLER)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
