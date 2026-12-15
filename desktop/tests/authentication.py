"""Only synthetic accounts and loopback pages, in the isolated desktop-test host."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import uuid
import threading
from urllib.parse import urlsplit, parse_qs
from pathlib import Path
import subprocess
import tempfile

from browser import BACKGROUND, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for

XMU = "https://idp.xmu.edu.cn/idp/shibboleth"


class Site(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def redirect(self, path):
        self.send_response(303)
        self.send_header("Location", path)
        self.end_headers()

    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/" and self.server.mode == "stale":
            self.server.started.set()
            self.server.proceed.wait(15)
        if path == "/" and self.server.mode in ("consent", "repeat-terms", "unsafe-terms"):
            return self.redirect("/idp/profile/terms")
        if path == "/" and self.server.mode == "legacy":
            return self.redirect("/legacy?state=private-form")
        if path == "/legacy":
            self.server.unsafe = True
        if path == "/" and self.server.mode == "untrusted":
            return self.redirect(f"http://localhost:{self.server.server_port}/authserver/login")
        if path == "/":
            return self.redirect("/authserver/login?execution=private-form")
        if path == "/switched":
            self.server.switches += 1
        if path == "/hold":
            self.server.release.wait(10)
        if path.startswith("/edit/"):
            self.server.edits.append(path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if path == "/authserver/login":
            if self.server.mode == "submit-switch":
                self.wfile.write('<form method="post"><button>账号登录</button></form>'.encode())
                return
            if self.server.mode == "wrong-form":
                self.wfile.write(b"""<script>addEventListener("DOMContentLoaded",()=>document.querySelector('form').action=
                    location.href.replace('127.0.0.1','localhost'))</script>""")
            if self.server.mode == "challenge":
                self.wfile.write(b'<input autocomplete="one-time-code">')
            if self.server.mode == "manual":
                if not BACKGROUND:
                    self.wfile.write(b"""
                      <style>body{font:20px system-ui;margin:24px}div{line-height:50px}
                      input{font:inherit;width:220px;height:46px;display:block}</style>
                      <div>Research</div><script>
                        document.addEventListener('selectionchange',()=>{
                          if(getSelection().toString()==='Research')fetch('/edit/selected')
                        })
                        addEventListener('copy',()=>fetch('/edit/copy'))
                        addEventListener('focusin',e=>fetch('/edit/focus-'+e.target.name))
                        addEventListener('input',e=>{
                          if(e.target.value==='Research')fetch('/edit/'+e.target.name)
                        })
                      </script>""")
                self.wfile.write(b"<script>fetch('/hold').then(() => location.replace('/idp/profile/terms'))</script>")
            if self.server.mode in ("delayed", "no-account"):
                self.wfile.write("""<main>企业微信扫码登录</main><a hidden onclick="
                    fetch('/switched');this.hidden=true;setTimeout(()=>document.querySelector('form').hidden=false,450)">
                    <span>账号登录</span></a>
                    <script>addEventListener('DOMContentLoaded',()=>{
                      document.querySelector('form').hidden=true;
                      setTimeout(()=>document.querySelector('a').hidden=false,250);
                    })</script>""".encode())
            if self.server.mode == "switch":
                self.wfile.write(b"""<button onclick="this.hidden=true;document.querySelector('form').hidden=false">
                    Password login</button><script>addEventListener('DOMContentLoaded',()=>document.querySelector('form').hidden=true)</script>""")
            if "again" in self.path:
                self.wfile.write(b'<div role="alert">Invalid username or password</div>')
            self.wfile.write(b"""<title>CAS</title>
                <form method="post" id="pwdFromId" action="/authserver/login">
                <input name="username"><input type="password" name="password">
                <a id="login_submit" href="javascript:void(0);" onclick="this.closest('form').requestSubmit()">Login</a>
                </form>""")
        elif path in ("/idp/profile/terms", "/idp/profile/release"):
            terms = path.endswith("terms")
            field = ("_eventId_TermsRejected" if terms else "_eventId_AttributeReleaseRejected")
            choice = ('type="checkbox" name="_shib_idp_consentIds" value="terms" required' if terms else
                      'type="radio" name="_shib_idp_consentOptions" value="_shib_idp_globalConsent"')
            if self.server.mode == "unsafe-terms":
                self.wfile.write(b'<input autocomplete="one-time-code">')
            self.wfile.write(f"""<form method="post" onsubmit="return false">
               <input type="hidden" name="execution" value="private-form">
               <input {choice}><button name="_eventId_proceed" value="yes">Accept</button>
               </form><button name="{field}">Reject</button>""".encode())
        elif path == "/landing":
            self.wfile.write(b"<main>Published results</main>")

    def do_POST(self):
        values = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode())
        if self.path.startswith("/idp/profile/"):
            terms = self.path.endswith("terms")
            choice = {"_shib_idp_consentIds": ["terms"]} if terms else {"_shib_idp_consentOptions": ["_shib_idp_globalConsent"]}
            self.server.posts.append(values == dict(choice, execution=["private-form"], _eventId_proceed=["yes"]))
            if self.server.mode == "repeat-terms":
                return self.redirect("/idp/profile/terms")
            return self.redirect("/idp/profile/release" if terms else f"http://localhost:{self.server.server_port}/landing")
        password = "prior-pass" if self.server.mode == "updated" else "sample-pass"
        self.server.posts.append(values == {"username": ["sample-user"], "password": [password]})
        if self.server.mode == "delayed":
            return self.redirect("/idp/profile/terms")
        if self.server.mode == "shared":
            assert self.server.finish_login.wait(15)
        if self.server.mode == "reject":
            return self.redirect("/authserver/login?again")
        if self.server.mode == "wrong-after-login":
            return self.redirect("/landing")
        self.redirect(f"http://localhost:{self.server.server_port}/landing")


def visit(home, server):
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_AUTH_RECEIPT="lost",
               AI4LD_TEST_CARSI_TARGETS="incites.clarivate.com",
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/wayfless")
    if not BACKGROUND:
        env["AI4LD_TEST_EDITING"] = "1"
    keychain = server.keychain
    if keychain:
        assert BACKGROUND
        temporary = home / "review.keychain-db"
        assert not temporary.exists()
        server.temporary = temporary, env
        env["AI4LD_KEYCHAIN_SAMPLE"] = keychain
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    trace = home / "trace.log"
    trace.touch(mode=0o600)
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        result = subprocess.run([cli, "access", *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=15)
        for secret in ("prior-pass", "sample-user", "sample-pass", "private-form"):
            assert secret not in result.stdout + result.stderr
        assert result.returncode == 0
        return json.loads(result.stdout)

    school = access("institution", XMU)
    def pending(service):
        attempt = access("prepare", service, "--background")["latest"]["id"]
        wait_for(lambda: access("progress", attempt)["latest"].get("interventions"))
        request, = access("progress", attempt)["latest"]["interventions"]
        assert not request["presented"] and not server.posts
        assert not access("progress", attempt)["latest"].get("automatic_login_authorized")
        return attempt, request["page"]["id"]

    def manual(service, mode):
        server.mode = mode
        server.posts.clear()
        attempt, _ = pending(service)
        access("cancel", attempt)
        assert access("wait", attempt)["latest"]["outcome"] == "Cancelled"
        assert not server.posts
    sid = access("add", "--carsi", "INCITES 数据库")["services"][0]["id"]
    if not keychain:
        with desktop(home, dict(env, AI4LD_TEST_VAULT_UNAVAILABLE="1")) as ui:
            ui.step("access")
            wait_for(lambda: "厦门大学" in ui.view()["access"])
            ui.step("edit-credentials")
            assert access("credential-status") == {"configured": None, "available": False, "action": "check_keychain"}
            wait_for(lambda: "无法读取系统钥匙串" in ui.view()["access"])
            active, page = pending(sid)
            ui.step("sample-account")
            ui.step("save-credentials")
            wait_for(lambda: "无法将凭据保存" in ui.view()["access"])
            assert access("progress", active)["latest"]["interventions"][0]["page"]["id"] == page
            access("cancel", active)
            assert access("wait", active)["latest"]["outcome"] == "Cancelled"
            ui.step("exit")
            assert ui.app.wait(timeout=10) == 0
    with desktop(home, env) as ui:
        ui.step("access")
        wait_for(lambda: "厦门大学" in ui.view()["access"])
        assert access("credential-status") == {"configured": False, "available": False, "action": "save_or_sign_in"}
        ui.step("edit-credentials")
        wait_for(lambda: "未保存" in ui.view()["access"])
        if not BACKGROUND:
            ui.screenshot("credentials-empty")
        ui.step("sample-previous")
        ui.step("save-credentials")
        wait_for(lambda: "已保存" in ui.view()["access"])
        assert access("credential-status") == {"configured": True, "available": True, "action": None}
        ui.step("sample-account")
        ui.step("save-credentials")
        wait_for(lambda: "已保存" in ui.view()["access"])
        if keychain:
            ui.step("reset")
            wait_for(lambda: "完整重置" in ui.view()["prompt"])
            ui.step("confirm")
            assert ui.app.wait(timeout=10) == 0
            assert not (home / "Library/Application Support/AI4ld/Chromium/Literature").exists()
        else:
            ui.step("exit")
            assert ui.app.wait(timeout=10) == 0
    with desktop(home, env) as ui:
        ui.step("access")
        wait_for(lambda: "厦门大学" in ui.view()["access"])
        if keychain:
            assert temporary.is_file()
            assert access("credential-status")["available"]
        ui.step("edit-credentials")
        wait_for(lambda: ("已保存" if keychain else "未保存") in ui.view()["access"])
        if not keychain:
            ui.step("sample-account")
            ui.step("save-credentials")
            wait_for(lambda: "已保存" in ui.view()["access"])
        result = access("prepare", sid, "--timeout", "5")
        assert server.posts == [True] and result["latest"]["outcome"] == "Opened"
        assert result["latest"]["automatic_login_authorized"]
        if BACKGROUND and not keychain:
            server.mode = "wrong-after-login"
            server.posts.clear()
            start = trace.stat().st_size
            failed = access("prepare", sid, "--timeout", "8")
            events = trace.read_text()[start:]
            assert server.posts == [True] and events.count("auth.login_dispatched") == 1
            assert failed["latest"]["outcome"] == "Failed" and "目标主机" in failed["latest"]["error"], failed
            assert failed["page"] == result["page"] and "entry.portal" not in events
        server.mode = "delayed"
        server.posts.clear()
        start = trace.stat().st_size
        result = access("prepare", sid, "--timeout", "6")
        records = [row.split() for row in trace.read_text()[start:].splitlines()]
        login, = [row for row in records if row[3] == "auth.login_dispatched"]
        steps = [row[3] for row in records if row[2] == login[2]]
        assert steps.count("document.post") == 3 and "auth.account_dispatched" in steps, steps
        assert server.switches == 1 and server.posts == [True, True, True], (server.switches,server.posts,result)
        assert result["latest"]["outcome"] == "Opened"
        server.mode = "shared"
        server.posts.clear()
        first = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: server.posts == [True])
        other = access("prepare", sid, "--background")["latest"]["id"]
        try:
            access("cancel", first)
            cancelled = access("wait", first)["latest"]
            assert cancelled["outcome"] == "Cancelled" and cancelled["automatic_login_authorized"]
        finally:
            server.finish_login.set()
        assert access("wait", other)["latest"]["outcome"] == "Opened"
        assert server.posts == [True]
        # The server has already received the login. Changing credentials
        # must settle the old task without replaying or forgetting that fact.
        server.finish_login.clear()
        server.posts.clear()
        previous = access("status", sid)["page"]
        sent = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: server.posts == [True])
        try:
            ui.step("sample-previous")
            ui.step("save-credentials")
            wait_for(lambda: "已保存" in ui.view()["access"])
            changed = access("progress", sent)
            assert changed["latest"]["settled"] and changed["latest"]["automatic_login_authorized"]
            assert changed["latest"]["reason"] == "institution_credentials_changed"
            assert changed["page"] == previous and server.posts == [True]
        finally:
            server.finish_login.set()
        ui.step("sample-account")
        ui.step("save-credentials")
        wait_for(lambda: "已保存" in ui.view()["access"])
        server.mode = "legacy"
        server.unsafe = False
        server.posts.clear()
        result = access("prepare", sid, "--timeout", "4")
        assert not server.unsafe and server.posts == [True] and result["latest"]["outcome"] == "Opened"
        server.mode = "switch"
        server.posts.clear()
        result = access("prepare", sid, "--timeout", "5")
        assert server.posts == [True] and result["latest"]["outcome"] == "Opened"
        server.mode = "reject"
        result = access("prepare", sid, "--timeout", "5")
        assert server.posts == [True, True]
        assert result["latest"].get("error") == "institution_credentials_rejected"
        assert result["latest"]["automatic_login_authorized"]
        assert result["prepared"]
        manual(sid, "submit-switch")
        manual(sid, "wrong-form")
        manual(sid, "challenge")
        manual(sid, "untrusted")
        direct = access("add", "--direct", f"http://entry.test:{server.server_port}/authserver/login")["services"][-1]["id"]
        manual(direct, "valid")
        school = access("institution", "https://idp.afc.edu.cn/idp/shibboleth", "--revision", school["institution_revision"])
        assert access("credential-status")["action"] == "select_xmu"
        manual(sid, "valid")
        school = access("institution", XMU, "--revision", school["institution_revision"])
        independent, _ = pending(direct)
        server.mode = "stale"
        attempt = access("prepare", sid, "--background")["latest"]["id"]
        assert server.started.wait(5)
        shared = access("prepare", sid, "--background")["latest"]["id"]
        next_id = access("add", "--carsi", "NATURE")["services"][-1]["id"]
        queued = access("prepare", next_id, "--background")["latest"]["id"]
        ui.step("sample-previous")
        ui.step("save-credentials")
        wait_for(lambda: "已保存" in ui.view()["access"])
        server.proceed.set()
        for call in (attempt, shared, queued):
            old = access("progress", call)["latest"]
            assert old["settled"] and old["reason"] == "institution_credentials_changed", old
            assert old["dispatched"] == (call != queued) and not old.get("interventions")
        assert not server.posts
        assert access("progress", independent)["latest"]["interventions"]
        access("cancel", independent)
        assert access("wait", independent)["latest"]["outcome"] == "Cancelled"
        server.mode = "updated"
        updated = access("prepare", sid, "--timeout", "5")
        assert updated["latest"]["outcome"] == "Opened" and server.posts == [True]
        server.posts.clear()
        server.mode = "challenge"
        revoked, _ = pending(sid)
        ui.step("delete-credentials")
        wait_for(lambda: "确认删除" in ui.view()["access"])
        ui.step("delete-credentials")
        wait_for(lambda: "未保存" in ui.view()["access"])
        assert not access("credential-status")["configured"]
        deleted = access("wait", revoked)
        assert deleted["latest"]["reason"] == "institution_credentials_changed"
        assert deleted["page"] == updated["page"] and not server.posts
        server.keychain = None
        manual(sid, "valid")
        manual(sid, "no-account")
        assert server.switches == 2
        server.mode = "manual"
        attempt, page = pending(sid)
        if not BACKGROUND:
            request, = access("progress", attempt)["latest"]["interventions"]
            access("present", sid, request["id"], request["revision"])
            wait_for(lambda: not ui.view()["access"] and ui.view().get("selected") == "任务 · CAS")
            ui.screenshot("authentication-manual")
            for cmd, expected in [(f"click {page} 49 49 2", "selected"), ("c", "copy"),
                                  (f"click {page} 49 99 1", "focus-username"), ("v", "username"),
                                  (f"click {page} 49 149 1", "focus-password"), ("v", "password")]:
                ui.step("edit " + cmd)
                wait_for(lambda: "/edit/" + expected in server.edits)
                print("CAS", expected)
        server.release.set()
        wait_for(lambda: len(server.posts) == 2)
        resumed = access("wait", attempt)["latest"]
        assert resumed["outcome"] == "Opened" and resumed["target_page_id"] == page
        manual(sid, "unsafe-terms")
        server.mode = "repeat-terms"
        attempt = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: access("progress", attempt)["latest"].get("interventions"))
        access("cancel", attempt)
        assert access("wait", attempt)["latest"]["outcome"] == "Cancelled"
        assert server.posts == [True]
        server.mode = "consent"
        server.posts.clear()
        result = access("prepare", sid, "--timeout", "4")
        assert server.posts == [True, True] and result["latest"]["outcome"] == "Opened"
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0

        assert "authentication receipt dropped" in ui.remaining_events()
        config = (home / "Library/Application Support/AI4ld/config.toml").read_text()
        for secret in ("sample-user","sample-pass","prior-pass","private-form"):
            assert secret not in config
        observed = trace.read_text()
        for stage in ("auth.account_dispatched", "auth.login_dispatched", "document.post",
                      "auth.terms_dispatched", "auth.release_dispatched", "landing.target"):
            assert stage in observed, stage
        for secret in ("sample-user", "sample-pass", "prior-pass", "private-form", "http", "authserver"):
            assert secret not in observed


# The isolated driver owns the temporary root through helper shutdown.
with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site:
    site.temporary = None
    site.keychain = uuid.uuid4().hex if os.environ.get("AI4LD_REVIEW_KEYCHAIN") else None
    site.edits = []
    site.finish_login = threading.Event()
    site.started = threading.Event()
    site.proceed = threading.Event()
    site.release = threading.Event()
    site.switches = 0
    site.posts = []
    site.mode = "valid"
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        visit(Path(tempfile.mkdtemp(dir=TEMP_ROOT)), site)
    finally:
        site.shutdown()
        if site.temporary and site.temporary[0].exists():
            # Also clean up on failure after a write. Never use a default path here.
            keychain, env = site.temporary
            subprocess.run(["/usr/bin/security","delete-keychain",str(keychain)],env=env,
                           cwd=env["HOME"], check=True, timeout=10, capture_output=True)
            assert not keychain.exists()
print("PASS", EVIDENCE)
