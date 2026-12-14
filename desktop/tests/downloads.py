"""Ordinary downloads from a real CEF user page in an isolated HOME."""
from session import offline_cli, select_paper
from browser import EXE, CALLER, BACKGROUND, helpers, alive, window_id, EVIDENCE, TEMP_ROOT, desktop, wait_for, paint_signal
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
from queue import Queue
import threading


DATA = b"station,tide\nNorth,12.5\n"


CHUNK = b"A" * 131072


class Archive(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        if self.path == "/finish-popup":
            assert self.server.finish_popup.wait(30)
            self.end_headers()
            return
        if self.path == "/broken":
            self.send_header("Content-Disposition", 'attachment; filename="incomplete.csv"')
            self.send_header("Content-Type", "text/csv")
            self.send_header("Content-Length", str(2 * len(CHUNK)))
            self.end_headers()
            self.wfile.write(CHUNK)
            return
        if self.path.startswith("/slow"):
            self.send_header("Content-Disposition", 'attachment; filename="observations.csv"')
            self.send_header("Content-Type", "text/csv")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.end_headers()
            if self.path != "/slow8":
                self.wfile.write(CHUNK)
            self.connection.settimeout(20)
            if not self.connection.recv(1):
                self.server.closed.put(self.path)
            return
        if self.path in ("/file", "/left", "/right"):
            data = DATA if self.path == "/file" else CHUNK * 2 + self.path.encode()
            self.server.cookies.append(self.headers.get("Cookie"))
            self.send_header("Content-Disposition", 'attachment; filename="tides.csv"')
            self.send_header("Content-Type", "text/csv")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            if self.path != "/file":
                self.wfile.write(CHUNK)
                assert self.server.release.wait(15)
                data = data[len(CHUNK):]
            self.wfile.write(data)
            return
        self.send_header("Content-Type", "text/html")
        if self.path == "/paper":
            self.send_header("Set-Cookie", "access=sample; Path=/; HttpOnly")
        self.end_headers()
        if self.path == "/paper":
            self.wfile.write(b"""<title>Field observations</title>
              <button style="height:90px;width:240px" onclick="choose(this)">Download CSV</button>
              <script>
              let step = INITIAL;
              function choose(button) {
                if (++step === 1) {location.href='/file'; button.textContent='Open appendix'}
                else if (step === 2) {window.open('/popup'); button.textContent='Download measurements'}
                else if (step === 3) location.href='/left';
                else if (step === 7) location.href='/broken';
                else if (step === 9) location.href='/file';
                else location.href='/slow'+step;
              }</script>""".replace(b"INITIAL", b"0" if self.server.paths.count("/paper") == 1 else b"6"))
            self.wfile.write(paint_signal())
        if self.path == "/popup":
            self.wfile.write(b"""<title>Appendix</title><h1>Field data</h1>
              <script>
                fetch('/finish-popup').then(() => { window.close(); });
                location.href='/right';
              </script>""")


def import_supplement(query, paper, path):
    before = query("material", "list", paper)
    print("before import", before)
    assert before["paper_id"] == paper and before["items"] == []
    imported = query("material", "import", paper, "supplement", path)
    after = query("material", "list", paper)
    print("after import", after)
    assert after["paper_id"] == paper and after["items"] == [imported]
    assert imported["paper_id"] == paper and imported["kind"] == "supplement"
    assert imported["filename"] == path.name and imported["acquisition"] == "import"
    assert imported["availability"] == "available"
    original = Path(imported["path"])
    assert not original.samefile(path)
    assert path.read_bytes() == original.read_bytes() == DATA


def visit(home, server):
    downloads = home / "Downloads"
    downloads.mkdir()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper")
    if BACKGROUND:
        (home / "AI4LD_DESKTOP_SAMPLE").touch()
        _, query = offline_cli(home, env)
        _, _, paper = select_paper(home, env, CALLER, query)
    with desktop(home, env) as ui:
        ui.step("open")
        page = ui.event()
        assert page.startswith("isolated contexts ")
        wait_for(lambda: "/painted/paper" in server.paths)
        ui.step("article " + page.split()[-1])
        wait_for(lambda: server.cookies)
        assert server.cookies == ["access=sample"]
        path = downloads / "tides.csv"
        wait_for(lambda: path.is_file() and path.read_bytes() == DATA)
        print("saved", path, path.read_bytes())
        wait_for(lambda: any(str(path) in row for row in ui.view()["downloads"]))
        if BACKGROUND:
            import_supplement(query, paper, path)
        ui.step("article " + page.split()[-1])
        wait_for(lambda: ui.view().get("selected") == "Appendix" and "/right" in server.paths)
        ui.step("first")
        wait_for(lambda: ui.view().get("selected") == "Field observations")
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/left" in server.paths)
        assert server.cookies == ["access=sample"] * 3
        wait_for(lambda: sum("下载 · 128 KiB" in row and "tides.csv" in row
                             for row in ui.view()["downloads"]) == 2)
        print("progress", ui.view()["downloads"])
        if not BACKGROUND:
            ui.screenshot("download-progress")
        ui.step("close_second")
        wait_for(lambda: "等待" in ui.view()["reason"] and "取消" in ui.view()["reason"])
        assert ui.view()["tabs"] == ["Field observations", "Appendix"]
        server.finish_popup.set()
        wait_for(lambda: "Appendix" in ui.view()["closing"])
        ui.step("clear")
        wait_for(lambda: "2 项下载" in ui.view()["prompt"])
        preview = ui.view()["prompt"]
        assert preview.count("tides.csv") == 2 and "一并取消" in preview
        print("preview", preview)
        if not BACKGROUND:
            ui.screenshot("download-preview")
        ui.step("keep")
        wait_for(lambda: not ui.view()["prompt"])
        if not BACKGROUND:
            ui.step("hide")
            wait_for(lambda: window_id(ui.app.pid) is None)
        server.release.set()
        wait_for(lambda: len(list(downloads.glob("*.csv"))) == 3)
        saved = {p.name: p.read_bytes() for p in downloads.glob("*.csv")}
        print("concurrent", {p: d[-10:] for p, d in saved.items()})
        assert saved[path.name] == DATA
        assert set(saved.values()) == {DATA, CHUNK * 2 + b"/left", CHUNK * 2 + b"/right"}
        wait_for(lambda: len([row for row in ui.view()["downloads"] if "已保存" in row]) == 3)
        wait_for(lambda: ui.view()["tabs"] == ["Field observations"])
        rows = ui.view()["downloads"]
        assert all(any(str(downloads / name) in row for row in rows) for name in saved), rows
        if not BACKGROUND:
            subprocess.run([EXE], cwd=home, env=env, timeout=10, check=True)
            wait_for(lambda: window_id(ui.app.pid))
            ui.screenshot("download-saved")
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/slow4" in server.paths and
                 any("observations.csv" in row and "下载 · 128 KiB" in row
                     for row in ui.view()["downloads"]))
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/slow5" in server.paths and
                 sum("128 KiB" in row for row in ui.view()["downloads"]) == 2)
        ui.step("cancel_download")
        assert server.closed.get(timeout=5) == "/slow5"
        wait_for(lambda: any("已取消" in row for row in ui.view()["downloads"]))
        steps = ui.view()["cancellation"]
        print("cancel", steps)
        assert "正在取消" in steps[0] and "已取消" in steps[-1], steps
        assert sum("128 KiB" in row for row in ui.view()["downloads"]) == 1
        ui.step("dismiss_download")
        wait_for(lambda: len(ui.view()["downloads"]) == 4)
        assert {p.name: p.read_bytes() for p in downloads.glob("*.csv")} == saved
        ui.step("clear")
        wait_for(lambda: "1 项下载" in ui.view()["prompt"])
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/slow6" in server.paths and
                 sum("128 KiB" in row for row in ui.view()["downloads"]) == 2)
        ui.step("confirm")
        wait_for(lambda: "占用已变化" in ui.view()["prompt"])
        preview = ui.view()["prompt"]
        print("changed", preview)
        assert "2 项下载" in preview and "新增" in preview and server.closed.empty()
        ui.step("confirm")
        assert {server.closed.get(timeout=5) for _ in range(2)} == {"/slow4", "/slow6"}
        wait_for(lambda: not ui.view()["prompt"] and not ui.view()["tabs"])
        assert {p.name: p.read_bytes() for p in downloads.iterdir()} == saved
        assert {ui.event().split()[0] for _ in range(2)} == {"closed"}

        ui.step("open")
        page = ui.event()
        assert page.startswith("isolated contexts ")
        wait_for(lambda: server.paths.count("/painted/paper") == 2)
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/broken" in server.paths and ui.view()["downloads"] and
                 "下载中断" in ui.view()["downloads"][0])
        failure = ui.view()["downloads"][0]
        print("interrupted", failure)
        assert "incomplete.csv" in failure and "未完整" in failure
        assert {p.name: p.read_bytes() for p in downloads.iterdir()} == saved
        if not BACKGROUND:
            ui.screenshot("download-interrupted")
        ui.step("article " + page.split()[-1])
        wait_for(lambda: "/slow8" in server.paths and "正在下载 · 0 B" in ui.view()["downloads"][0])
        print("before body", ui.view()["downloads"])
        ui.step("block_downloads " + page.split()[-1])
        assert ui.event() == "blocked " + page.split()[-1]
        ui.step("article " + page.split()[-1])
        wait_for(lambda: server.paths.count("/file") == 2)
        wait_for(lambda: "下载权限" in ui.view()["reason"])
        assert {p.name: p.read_bytes() for p in downloads.glob("*.csv")} == saved
        observed = helpers(ui.app.pid)
        ui.step("quit")
        wait_for(lambda: "退出浏览器" in ui.view()["prompt"])
        assert "1 项下载" in ui.view()["prompt"] and "observations.csv" in ui.view()["prompt"]
        ui.step("confirm")
        assert server.closed.get(timeout=5) == "/slow8"
        assert ui.app.wait(timeout=10) == 0
        wait_for(lambda: not any(map(alive, observed)))
        assert {p.name: p.read_bytes() for p in downloads.iterdir()} == saved

    if BACKGROUND:
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="download-", dir=TEMP_ROOT) as home, \
            ThreadingHTTPServer(("127.0.0.1", 0), Archive) as http:
        http.closed = Queue()
        http.finish_popup = threading.Event()
        http.paths = []
        http.release = threading.Event()
        http.cookies = []
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
