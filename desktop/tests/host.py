"""Cross-process cold starts against an isolated desktop-test bundle."""

from browser import TEMP_ROOT, MODE, Desktop, APP, EXE, DESKTOP, EVIDENCE, alive, capture, window_id, wait_for
from queue import Queue
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import threading
import time


def compile_caller(*options):
    if caller := os.environ.get("AI4LD_REVIEW_CALLER"):
        return caller
    lines = subprocess.check_output(
        [
            "cargo",
            "test",
            "--locked",
            "--offline",
            "-p",
            "ai4ld-core",
            "--no-run",
            "--test",
            "browser",
            "--message-format=json",
            *options,
        ],
        cwd=DESKTOP.parent,
        text=True,
    )
    return next(
        row["executable"] for row in map(json.loads, lines.splitlines()) if row.get("executable")
    )


def cold_start(home, env, caller, server):
    (home / "Applications").mkdir()
    (home / "Applications/AI4ld.app").symlink_to(APP)
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    args = [caller, "--ignored", "--exact", "desktop_caller", "--nocapture"]
    hosts = set()

    def connect(index=None):
        caller_env = env.copy()
        if index is not None:
            caller_env["AI4LD_COLD_GET"] = f"http://127.0.0.1:{server.server_port}/cold/{index}"
        output = subprocess.check_output(args, cwd=home, env=caller_env, text=True, timeout=25)
        result = next(line for line in output.splitlines() if line.startswith("host "))
        _, pid, instance = result.split()
        hosts.add(int(pid))
        print(result, flush=True)
        return int(pid), instance

    def crash(pid):
        os.kill(pid, signal.SIGKILL)
        wait_for(lambda: not alive(pid))
        hosts.remove(pid)

    def concurrent_start():
        with subprocess.Popen([EVIDENCE / "focus"], stdout=subprocess.PIPE, text=True) as monitor:
            try:
                first = monitor.stdout.readline().strip()
                assert first.startswith("front "), first
                with ThreadPoolExecutor(max_workers=6) as pool:
                    starts = set(pool.map(connect, range(6)))
                assert len(starts) == 1
                pid, instance = starts.pop()
                time.sleep(0.5)  # Observe activation after the last response.
            finally:
                monitor.terminate()
                observations = [first, *monitor.communicate()[0].splitlines()]
                print("foreground", [s for s in observations if s.startswith("front ")])
                assert monitor.returncode == -signal.SIGTERM, monitor.returncode
        assert f"visible {pid}" not in observations
        assert f"front {pid}" not in observations
        print("no foreground or visible window for background PID", pid)
        print("cold requests", server.arrivals)
        assert sorted(server.arrivals) == [f"/cold/{i}" for i in range(6)]
        return pid, instance

    try:
        pid, instance = connect() if MODE == "foreground" else concurrent_start()
        assert not visible(pid)
        if MODE != "background":
            subprocess.run([EXE], env=env, cwd=home, check=True, timeout=10)
            wait_for(lambda: visible(pid))
            assert connect() == (pid, instance)
            capture(pid, "background-reopened")
        if MODE == "foreground":
            crash(pid)
            return
        with subprocess.Popen(
            args,
            cwd=home,
            env={**env, "WAIT_FOR_RESTART": "1"},
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as previous:
            try:
                assert (
                    next(s.strip() for s in previous.stdout if s.startswith("host "))
                    == f"host {pid} {instance}"
                )
                crash(pid)
                new, new_id = connect()
                assert new != pid and new_id != instance
                assert "test result: ok." in previous.communicate("\n", timeout=10)[0]
                assert previous.returncode == 0
                crash(new)
            finally:
                if previous.poll() is None:
                    previous.kill()
    finally:
        for pid in hosts:
            if alive(pid):
                os.kill(pid, signal.SIGKILL)


def visible(pid):
    return window_id(pid) is not None


class Article(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/cold/"):
            self.server.arrivals.append(self.path)
            self.send_response(200)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(self.path.encode())
            return
        if self.path.startswith("/document/"):
            self.server.documents.put(self.path)
        self.send_response(204 if self.path == "/probe" and not self.server.probe.is_set() else 200)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.path == "/article":
            self.server.loads += 1
            self.wfile.write(b"""<!doctype html><style>body{margin:10%;color:#163f36;font:20px system-ui}</style>
            <title>Open Research</title><h1>Open Research</h1><p>Unsaved document ID</p><strong></strong>
            <script>
            const id=crypto.randomUUID();
            document.querySelector('strong').textContent=id;
            const painted = action => requestAnimationFrame(() => requestAnimationFrame(action));
            const probe = async () => {
                if ((await fetch('/probe')).status === 200) {
                    painted(() => fetch('/document/'+id+'/reopened'));
                } else {
                    setTimeout(probe,300);
                }
            };
            probe();
            painted(() => fetch('/document/'+id+'/created'));
            </script>""")


def retained(home, env):
    cli = DESKTOP.parent / "target/debug/ai4ld"
    (home / ".gitconfig").write_text("[user]\n  name = Research\n  email = reader@example.org\n")
    subprocess.run([cli, "project", "create", "sample"], cwd=home, env=env, check=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Article) as http:
        http.documents, http.loads = Queue(), 0
        http.probe = threading.Event()
        threading.Thread(target=http.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{http.server_port}/article"
        with subprocess.Popen(
            [EXE],
            cwd=home,
            env={**env, "AI4LD_TEST_URL": url},
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        ) as app:

            try:
                ui = Desktop(app)
                step = ui.step
                step("open")
                doc = http.documents.get(timeout=10).split("/")[2]
                print("host", app.pid, "document", doc)
                first = ui.event(5)
                assert first.startswith("isolated contexts ")
                step("new")
                second = ui.event(5)
                assert second.startswith("isolated contexts ") and second != first
                print("pages", first, second)
                step("first")

                def article_selected():
                    state = ui.view()
                    return (
                        state["selected"] == "Open Research"
                        and state["address"] == url
                        and state["tabs"] == ["Open Research", "新标签页"]
                    )

                wait_for(article_selected)
                ui.screenshot("document")
                step("hide")
                wait_for(lambda: not visible(app.pid))
                assert app.poll() is None
                subprocess.run(
                    [
                        cli,
                        "run",
                        "start",
                        "--wait",
                        "--",
                        "/bin/sh",
                        "-c",
                        'echo "$PPID" > "$HOME/service"',
                    ],
                    cwd=home / "Research/sample/main",
                    env=env,
                    check=True,
                )
                runtime = int((home / "service").read_text())
                assert (home / ".ai4ld/exec.sock").is_socket()
                assert (home / ".ai4ld/browser.sock").is_socket()
                wait_for(lambda: not alive(runtime))
                print("execution service exited", runtime, "browser hidden", app.pid)
                assert not visible(app.pid)
                subprocess.run(
                    [
                        "open",
                        "--env",
                        f"HOME={home}",
                        "--env",
                        f"CFFIXED_USER_HOME={home}",
                        "--env",
                        f"TMPDIR={home}",
                        APP,
                    ],
                    env=env,
                    cwd=home,
                    check=True,
                )
                wait_for(lambda: visible(app.pid))
                wait_for(article_selected)
                http.probe.set()
                assert http.documents.get(timeout=10) == f"/document/{doc}/reopened"
                ui.screenshot("document-reopened")
                assert http.loads == 1
                assert app.poll() is None
                print("reopened", app.pid, "article loads", http.loads)
                step("exit")
                assert app.wait(timeout=10) == 0
                assert {ui.event(5), ui.event(5)} == {
                    f"closed {page.split()[-1]}" for page in (first, second)
                }
                assert not (home / ".ai4ld/browser.sock").exists()
            finally:
                if app.poll() is None:
                    app.kill()
                http.shutdown()


if __name__ == "__main__":
    EVIDENCE.mkdir(exist_ok=True)
    caller = compile_caller()
    for name in ("window", "focus"):
        subprocess.run(
            ["swiftc", DESKTOP / f"tests/{name}.swift", "-o", EVIDENCE / name], check=True
        )
    with tempfile.TemporaryDirectory(prefix="ai4ld-", dir=TEMP_ROOT) as root:
        home = Path(root) / "home"
        home.mkdir()
        env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home)
        try:
            with ThreadingHTTPServer(("127.0.0.1", 0), Article) as server:
                server.arrivals = []
                threading.Thread(target=server.serve_forever, daemon=True).start()
                try:
                    cold_start(home, env, caller, server)
                finally:
                    server.shutdown()
            if MODE != "background":
                retained(home, env)
        finally:
            home.rename(Path(root) / "finished")
    print("PASS", EVIDENCE)
