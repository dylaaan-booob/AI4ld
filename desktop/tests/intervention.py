"""An isolated business caller and the actual CEF host, without a research CLI."""

from browser import probe, TEMP_ROOT, BACKGROUND, CALLER, Desktop, EXE, EVIDENCE, paint_signal
from host import wait_for, visible
from task import milestone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import subprocess
import tempfile
import threading
import time


class Article(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        if self.path.startswith("/edit/"):
            return
        title = {"/entry": "Archive", "/popup": "Access", "/manual": "Supplement"}.get(
            self.path, "Reading"
        )
        action = (
            "window.open('/manual')"
            if self.path == "/popup"
            else "window.done=true;fetch('/confirmed/'+token)"
        )
        if self.path == "/reload":
            action = "location.href='/landing'"
        self.wfile.write(
            f"""<!doctype html><title>{title}</title>
            <style>body{{margin:24px;font:18px system-ui;color:#173637}}
            button{{padding:16px;font:inherit}} h1{{font:40px Georgia}}</style>
            <button onclick="{action}">Confirm</button>
            <h1>{title}</h1><p></p><script>window.token=crypto.randomUUID();
            document.querySelector('p').textContent=token;</script>""".encode()
        )
        self.wfile.write(b"""
            <section style="position:absolute;left:440px;top:24px">
                <div style="line-height:50px">Research</div>
                <input id="name" placeholder="Account">
                <input id="secret" type="password" placeholder="Password">
                <input id="locked" onpaste="event.preventDefault();report('blocked')" placeholder="No paste">
            </section>
            <style>input{display:block;font:inherit;height:46px;padding:0 10px}</style>
            <script>
            function report(event){fetch('/edit/'+event+location.pathname)}
            document.addEventListener('selectionchange',()=>{
                if(document.activeElement===document.body && getSelection().toString()==='Research')report('selected')
            });
            addEventListener('focusin',e=>{if(e.target.id)report('focus-'+e.target.id)});
            addEventListener('select',e=>{
                if(e.target.selectionStart===0 && e.target.selectionEnd===8)report('selected-'+e.target.id)
            });
            addEventListener('copy',()=>report('copy'));
            addEventListener('paste',e=>{if(!e.defaultPrevented)report('paste')});
            addEventListener('input',e=>report(e.target.value==='Research'?e.target.id:'unexpected'));
            </script>""")
        self.wfile.write(paint_signal(button=True))


def editing(ui, server, page, path):
    def send(command, expected):
        signal = "/edit/" + expected + path
        before = server.paths.count(signal)
        ui.step("edit " + command)
        wait_for(lambda: server.paths.count(signal) > before)

    ui.step("edit reset")
    send(f"click {page} 465 49 2", "selected")
    send("c", "copy")
    send(f"click {page} 465 99 1", "focus-name")
    send("v", "name")
    send("a", "selected-name")
    ui.step("edit reset")
    send("menu copy", "copy")
    send(f"click {page} 465 149 1", "focus-secret")
    send("menu paste", "secret")
    send("a", "selected-secret")
    ui.screenshot("editing" + path.replace("/", "-"))
    ui.step("edit reset")
    ui.step("edit c")
    ui.step("edit menu copy")
    send(f"click {page} 465 99 1", "focus-name")
    ui.step("edit check-empty")
    send(f"click {page} 465 49 2", "selected")
    send("c", "copy")
    send(f"click {page} 465 199 1", "focus-locked")
    send("v", "blocked")
    assert "/edit/locked" + path not in server.paths and "/edit/unexpected" + path not in server.paths


def read_only(ui, server, page=None):
    # AppKit menu items and keyboard equivalents take different paths.
    before = [p for p in server.paths if p.startswith("/edit/")]
    ui.step("edit v")
    ui.step("edit menu paste")
    if page:
        ui.step(f"edit click {page} 465 99 1")
        ui.step("edit v")
        ui.step("edit menu paste")
    time.sleep(0.2)
    assert [p for p in server.paths if p.startswith("/edit/")] == before


def visit(home, server, caller):
    env = dict(
        PATH="/usr/bin:/bin",
        HOME=home,
        CFFIXED_USER_HOME=home,
        AI4LD_TEST_EDITING="1",
        TMPDIR=home,
        AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/paper",
    )
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    with subprocess.Popen(
        [EXE], cwd=home, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
    ) as app:
        print("host", app.pid)
        try:
            ui = Desktop(app)
            step, view = ui.step, ui.view
            step("open")
            page = ui.event(5)
            assert page.startswith("isolated contexts ")
            wait_for(lambda: view().get("selected") == "Reading")
            step("focus")
            assert view()["focused"]
            args = [caller, "--ignored", "--exact", "intervention", "--nocapture"]
            with subprocess.Popen(
                args, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
            ) as work:
                try:
                    entry, opener, popup = milestone(work, "pending")
                    wait_for(lambda: len(view()["requests"]) == 2)
                    state = view()
                    assert state["focused"] and state["selected"] == "Reading"
                    assert len(state["requests"]) == 2 and "补充材料" in state["requests"][1]
                    assert "查阅档案" in state["requests"][0] and "确认访问" in state["requests"][0]
                    step("hide")
                    wait_for(lambda: not visible(app.pid))
                    # Both requests already exist before this UI starts listening.
                    step("reload_ui")
                    assert ui.event(5) == "ui loaded"
                    subprocess.run([EXE], env=env, cwd=home, check=True, timeout=10)
                    wait_for(lambda: visible(app.pid))
                    wait_for(lambda: view()["requests"] == state["requests"])
                    assert view()["selected"] == "Reading" and server.paths.count("/paper") == 1
                    wait_for(lambda: "/painted/paper" in server.paths)
                    ui.screenshot("intervention-pending")
                    editing(ui, server, page.split()[-1], "/paper")
                    step("present")
                    wait_for(lambda: view()["address"].endswith("/entry"))
                    step("review")
                    wait_for(lambda: any("复核中" in row for row in view()["requests"]))
                    print("", file=work.stdin, flush=True)
                    milestone(work, "denied")
                    wait_for(lambda: "未通过" in view()["requests"][0])
                    wait_for(lambda: "/painted/entry" in server.paths)
                    editing(ui, server, entry, "/entry")
                    step("first")
                    wait_for(lambda: view()["selected"] == "Reading")
                    read_only(ui, server)
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/entry"))
                    step(f"article {entry}")
                    wait_for(lambda: any(p.startswith("/confirmed/") for p in server.paths))
                    assert server.paths.count("/entry") == 1
                    ui.screenshot("intervention-entry")
                    print("", file=work.stdin, flush=True)
                    milestone(work, "resumed")
                    wait_for(lambda: len(view()["requests"]) == 1)
                    assert "占用" in view()["reason"]
                    step(f"article {entry}")
                    time.sleep(0.2)
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 1
                    ui.screenshot("intervention-resumed")
                    read_only(ui, server, entry)
                    step("hide")
                    wait_for(lambda: not visible(app.pid))
                    print("", file=work.stdin, flush=True)
                    wait_for(lambda: visible(app.pid))
                    wait_for(lambda: view()["address"].endswith("/popup"))
                    wait_for(lambda: "/painted/popup" in server.paths)
                    ui.screenshot("intervention-popup")
                    step(f"article {popup}")
                    wait_for(lambda: "/manual" in server.paths)
                    [child] = milestone(work, "manual")
                    wait_for(lambda: view()["address"].endswith("/manual"))
                    wait_for(lambda: "/painted/manual" in server.paths)
                    editing(ui, server, child, "/manual")
                    step(f"article {child}")
                    wait_for(lambda: len([p for p in server.paths if p.startswith("/confirmed/")]) == 2)
                    ui.screenshot("intervention-manual")
                    print("", file=work.stdin, flush=True)
                    milestone(work, "restored")
                    read_only(ui, server, child)
                    wait_for(lambda: not view()["requests"])
                    step(f"article {child}")
                    time.sleep(0.2)
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 2
                    assert server.paths.count("/popup") == server.paths.count("/manual") == 1
                    print(work.communicate("\n", timeout=10)[0])
                    assert work.returncode == 0
                finally:
                    if work.poll() is None:
                        work.kill()
            assert {ui.event(5) for _ in range(4)} == {
                f"closed {i}" for i in (entry, opener, popup, child)
            }
            args = [caller, "--ignored", "--exact", "intervention_races", "--nocapture"]
            with subprocess.Popen(
                args, cwd=home, env=env, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE
            ) as work:
                try:
                    [target] = milestone(work, "replace")
                    step("second")
                    wait_for(lambda: view()["address"].endswith("/reload"))
                    wait_for(lambda: server.paths.count("/painted/reload") == 1)
                    step(f"swap {target}")
                    milestone(work, "failed")
                    milestone(work, "navigate")
                    wait_for(lambda: view()["address"].endswith("/reload"))
                    wait_for(lambda: server.paths.count("/painted/reload") == 2)
                    ui.screenshot("intervention-review")
                    step(f"article {target}")
                    milestone(work, "expired")
                    wait_for(lambda: not view()["requests"])
                    wait_for(lambda: "/painted/landing" in server.paths)
                    read_only(ui, server, target)
                    step(f"article {target}")
                    time.sleep(0.2)
                    assert server.paths.count("/reload") == 2 and server.paths.count("/landing") == 1
                    assert len([p for p in server.paths if p.startswith("/confirmed/")]) == 2
                    print("", file=work.stdin, flush=True)
                    milestone(work, "reviewing")
                    wait_for(lambda: any("复核中" in row for row in view()["requests"]))
                    step("cancel_request")
                    wait_for(lambda: any("所有等待方" in r for r in view()["requests"]))
                    step("cancel_request")
                    print(work.communicate(timeout=6)[0])
                    assert work.returncode == 0
                    assert ui.event(5) == f"closed {target}"
                    read_only(ui, server)
                    assert not view()["requests"]
                finally:
                    if work.poll() is None:
                        work.kill()
            step("exit")
            assert app.wait(timeout=10) == 0
            assert ui.event(3) == "closed " + page.split()[-1]
        finally:
            if app.poll() is None:
                app.kill()


if __name__ == "__main__":
    assert not BACKGROUND
    probe("window")
    with (
        tempfile.TemporaryDirectory(prefix="assist-", dir=TEMP_ROOT) as home,
        ThreadingHTTPServer(("127.0.0.1", 0), Article) as http,
    ):
        http.paths = []
        threading.Thread(target=http.serve_forever, daemon=True).start()
        try:
            visit(Path(home), http, CALLER)
        finally:
            http.shutdown()
    print("PASS", EVIDENCE)
