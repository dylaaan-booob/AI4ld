"""CARSI in the hidden desktop. No publisher, institution or Portal traffic leaves loopback."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit, parse_qs

from browser import BACKGROUND, DESKTOP, EVIDENCE, TEMP_ROOT, desktop, wait_for

PRESELECT = ("/Shibboleth.sso/Login?entityID=https%3A%2F%2Fidp.xmu.edu.cn%2Fidp%2Fshibboleth"
             "&target=https%3A%2F%2Fds.carsi.edu.cn%2Fwxds")
PORTAL = "/resource/resource.php"
LOOKUP = "/resource/getResource.php"
DETAIL = "/resource/resourceDetail.php?id=17"
LOGIN = "/login/index.html"
PRODUCT = "化学化工新闻"
SCHOOL = "https://idp.xmu.edu.cn/idp/shibboleth"

# CARSI, 2026-12-14. Hidden CEF held the body fade-in at time zero.
# A long delay keeps the same observable state even on a rendering host.
FADE = """<body style="opacity:0;transition:opacity 1s 60s"><script>
  getComputedStyle(document.body).opacity;
  document.body.style.opacity = "1";
  document.addEventListener("click", () => {
    if (document.hidden && getComputedStyle(document.body).opacity === "0" &&
        document.body.getAnimations().some(a => a.transitionProperty === "opacity" && a.playState === "running"))
      navigator.sendBeacon("/fade" + location.pathname);
  }, {capture:true, once:true});
</script>"""

# Model the page's jQuery event contract. Network activity and redirects use native XHR.
DIRECTORY = """
<title>Portal</title>
<div hidden><button class="Btn1 searBtn">Search</button></div>
<div class="x-container shade">Loading</div><div class="loading-unit" hidden>Busy</div>
<div hidden id="panel">
  <input class="searchInput" id="searchKey">
  <button class="Btn1 searBtn" onclick="refresh()">Search</button>
  <input type="checkbox" name="onlyMySchool" id="onlyMySchool" checked
         onclick="isShowAll.value='y'; refresh()"><input id="isShowAll" value="n">
  <p>化学化工新闻&nbsp;</p>
</div>
<script>
const handlers = new Map();
function jQuery() { return jQuery.fn }
jQuery.fn = {
  on(key, cb) { handlers.set(key, cb); return this },
  off(suffix) { for(const key of handlers.keys()) if(key.endsWith(suffix)) handlers.delete(key) }
};
jQuery.active = 1;
function issue(query, flag) {
  const settings = {type:"GET", xhr:()=>new XMLHttpRequest(),
    url:"/resource/getResource.php?isShowAll="+flag+"&searchKey="+encodeURIComponent(query)};
  const proxy = {};
  function fire(event, data) {
    for(const [k,fn] of handlers) if(k.startsWith(event+".")) fn({}, proxy, settings, data)
  }
  fire("ajaxSend");
  const xhr = settings.xhr();
  xhr.open(settings.type,settings.url);
  xhr.onloadend=()=>{
    if(xhr.status===200) {
      let data;
      try { data=JSON.parse(xhr.responseText) } catch { data=xhr.responseText }
      fire("ajaxSuccess",data);
    } else fire("ajaxError");
    fire("ajaxComplete");
  };
  xhr.send();
}
function refresh() {
  if(document.querySelector(".shade")) fetch("/premature");
  issue("other","y");
  issue(searchKey.value,"n");
  issue(searchKey.value,isShowAll.value);
}
setTimeout(()=>panel.hidden=false, 80);
setTimeout(()=>document.querySelector(".shade").remove(), 350);
</script>"""


class Site(BaseHTTPRequestHandler):
    product = PRODUCT

    def log_message(self, *args):
        pass

    def do_GET(self):
        url = urlsplit(self.path)
        self.server.paths.append(self.path)
        mode = self.server.mode
        body = "<title>Publication</title><main>Articles</main>"
        if self.path == LOGIN and mode == "first" and self.server.paths.count(LOGIN) == 1:
            self.send_response(403)
            self.send_header("cf-mitigated", "challenge")
            self.send_header("Content-Type", "text/html")
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(b"<main>Verification</main><script>setTimeout(()=>location.reload(),600)</script>")
            return
        if self.path == PRESELECT:
            self.send_response(302)
            self.send_header("Location", "/authserver/login" if mode in ("cas", "denied") else "/wxds")
            self.end_headers()
            return
        if url.path == "/authserver/login":
            body = """<title>CAS</title><form method=post action="/authserver/login">
                <input name=username><input name=password type=password>
                <button>Sign in</button></form>"""
        elif url.path == LOGIN and not url.query and mode in ("first", "cas", "denied"):
            body = """
              <form id="idpForm" action="/Shibboleth.sso/Login" method=post>
                <input id="show"><input type=hidden name=entityID id="hid-inp">
                <ul class=typeahead hidden>
                  <li hidden><a>厦门大学</a></li>
                  <li onmouseover="this.classList.add('active')"><a>厦门大学（Xiamen University）</a></li>
                </ul>
                <button id="idpSkipButton">Login</button>
              </form>
              <script>
              const box=document.getElementById("show");
              box.oninput=()=>{if(box.value==="厦门大学") setTimeout(()=>document.querySelector("ul").hidden=false,100)};
              document.querySelector("li:not([hidden]) a").onclick=e=>{
                if(e.target.closest("li").classList.contains("active")){
                  document.getElementById("hid-inp").value="https://idp.xmu.edu.cn/idp/shibboleth";
                  box.value=e.target.textContent;
                }
              };
              </script>"""
        elif url.path == "/idp/profile/denied":
            body = '<div role="alert">Invalid credentials</div>'
        elif url.path == "/idp/profile/verify":
            body = """<title>Institution</title><main>Complete verification</main>
                      <script>fetch('/release').then(()=>location.href='/wxds')</script>"""
        elif url.path == "/release":
            assert self.server.release.wait(20)
        elif url.path == "/articles/verification":
            body = """<title>Verify you are human</title><h1>Verify you are human</h1>
                <script>fetch('/release').then(()=>setTimeout(()=>location.href='/articles',600))</script>"""
        elif url.path == "/busy" or (url.path == "/articles" and mode == "limited"):
            delay = 2 if url.path == "/busy" else 6
            self.server.until = time.monotonic() + delay
            self.send_response(503 if url.path == "/busy" else 429)
            self.send_header("Retry-After", str(delay))
            self.send_header("Content-Type","text/html")
            self.end_headers()
            self.wfile.write(b"<title>Limited</title><main>Try later</main>")
            return
        elif url.path == PORTAL:
            if mode == "first" and not self.server.release.is_set():
                self.send_response(302)
                self.send_header("Location", LOGIN)
                self.end_headers()
                return
            body = DIRECTORY
            if mode != "same":
                body = body.replace("hidden id=\"panel\"", "id=\"panel\"").replace('<div class="x-container shade">Loading</div>', "")
                body = body.replace("setTimeout(()=>document.querySelector", "//setTimeout(()=>document.querySelector")
            if mode in ("blank", "transparent"):
                body = '<body style="opacity:0">' + body
            if mode == "same":
                body = FADE + '<div style="opacity:0"><button class="Btn1 searBtn">Hidden</button></div>' + body
            if mode in ("blank", "broken-script"):
                # The failed historical page had controls but no working jQuery.
                body = body.split("<script>")[0] + '<script src="/vendor.js"></script>'
            if mode == "late":
                body = body.replace('fire("ajaxComplete");', 'fire("ajaxComplete");if(query==="化学化工新闻" && flag==="y")setTimeout(()=>location.href="/login/index.html?late",350)')
            if mode == "reload" and self.server.paths.count(PORTAL) == 1:
                body = body.replace('fire("ajaxComplete");', 'if(query==="化学化工新闻" && flag==="y"){location.reload();return}fire("ajaxComplete");')
            if mode == "pending":
                body = body.replace("issue(searchKey.value,isShowAll.value);", "")
        elif url.path == "/vendor.js":
            body = "<html>Please log in</html>"
        elif url.path == LOOKUP:
            params = parse_qs(url.query, keep_blank_values=True)
            query = params["searchKey"][0]
            if query == "other" or params["isShowAll"] != ["y"]:
                self.send_response(302)
                self.send_header("Location", LOGIN + "?unrelated")
                self.end_headers()
                return
            if (query and mode in ("xhr","near","foreign")) or (not query and mode == "filter"):
                url = LOGIN + ("x" if mode == "near" else "?expired")
                if mode == "foreign":
                    url = f"http://localhost:{self.server.server_port}" + url
                self.send_response(302)
                self.send_header("Location", url)
                self.end_headers()
                return
            record = dict(id="17", name=self.product, wayfless=DETAIL)
            records = [dict(record, name=self.product + " Plus", id="1"), record, record]
            if mode == "multiple":
                records.append(dict(record, id="2"))
            if mode == "missing":
                records = records[:1]
            if mode == "mismatch":
                records = [dict(record, wayfless=DETAIL.replace("17", "88"))]
            if mode == "unsafe":
                records = [dict(record, wayfless="https://example.invalid"+DETAIL)]
            body = json.dumps([{"filters":[]}, "2", {"res":[json.dumps(r) for r in records] if query else []}])
            if query and mode == "absent":
                body = json.dumps([{"filters":[]}, "2"])
            if query and mode == "damaged":
                body = json.dumps([{"res":[json.dumps(record), record]}])
            if query and mode in ("late", "html"):
                body = "<html>登录超时</html>"
        elif self.path == DETAIL or self.path == DETAIL.replace("17", "88"):
            if mode == "marked-detail" and self.server.paths.count(DETAIL) == 1:
                self.send_response(200)
                self.send_header("cf-mitigated", "challenge")
                self.send_header("Cache-Control", "no-store")
                self.send_header("Content-Type", "text/html;charset=UTF-8")
                self.end_headers()
                self.wfile.write("""<a href="javascript:gotoResource('17')">访问资源</a>
                  <script>function gotoResource() {fetch('/premature-click')}
                  setTimeout(() => location.reload(), 600)</script>""".encode())
                return
            if mode == "redirect-detail" and self.path == DETAIL:
                self.send_response(302)
                self.send_header("Location", DETAIL.replace("17", "88"))
                self.end_headers()
                return
            if mode == "detail":
                self.send_response(302)
                self.send_header("Location", LOGIN)
                self.end_headers()
                return
            body = """
              <a hidden href="javascript:gotoResource('no')">访问资源</a>
              <a href="javascript:gotoResource('17')">访问资源&nbsp;</a>
              <script>
              function gotoResource(id) {
                navigator.sendBeacon('/click/'+id);
                const target='http://localhost:'+location.port+'/articles';
                ACTION
              }
              </script>""".replace("ACTION", {
                  "popup": "const w=open('about:blank');setTimeout(()=>w.location=target,150)",
                  "race": "open(target);location.href=target",
                  "late-race": "open(target + '/verification');fetch('/release').then(()=>location.href=target)",
                  "unknown": "return",
              }.get(mode, "location.href=target"))
            if mode == "same":
                body = FADE + body
            if mode == "transparent":
                body = '<body style="opacity:0">' + body
            if mode == "detail-disappeared":
                body = """<title>Loading</title><script>
                  setTimeout(()=>location.href="/login/index.html?duringVisit",100)
                  </script>"""
            if mode == "expire-wait":
                body += '<script>setTimeout(()=>location.href="/login/index.html?duringVisit",300)</script>'
            if mode == "portal-limit":
                body += """<div class="loading-unit">Loading</div><script>
                  fetch('/release').then(()=>document.querySelector('.loading-unit').remove())
                  </script>"""
        self.send_response(200)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Type", "text/html;charset=UTF-8")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        try:
            self.wfile.write(body.encode())
        except (BrokenPipeError, ConnectionResetError):
            # Unrelated background requests can outlive their document.
            if url.path not in (LOOKUP, LOGIN, "/favicon.ico"):
                raise

    def do_POST(self):
        self.server.paths.append(self.path)
        if self.path == "/click/17":
            self.server.clicked = time.monotonic()
        if self.path == "/authserver/login":
            self.server.valid = parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode()) == {
                "username": ["sample-user"], "password": ["sample-pass"]}
            self.server.release.set()
            self.send_response(303)
            self.send_header("Location", "/wxds" if self.server.mode == "cas" else "/idp/profile/denied")
            self.end_headers()
            return
        if self.path == "/Shibboleth.sso/Login":
            assert parse_qs(self.rfile.read(int(self.headers["Content-Length"])).decode()) == {"entityID":[SCHOOL]}
            self.send_response(303)
            self.send_header("Location", "/idp/profile/verify" if self.server.mode == "first" else "/authserver/login")
            self.end_headers()
            return
        self.send_response(204)
        self.end_headers()


def visit(home, server):
    assert BACKGROUND
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_CARSI_TARGETS="cen.acs.org",
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/wayfless")
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    cli = DESKTOP.parent / "target/debug/ai4ld"

    def access(*args):
        result = subprocess.run([cli, "access", *args], cwd=home, env=env,
                                text=True, capture_output=True, timeout=35)
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    access("institution", SCHOOL)
    sid = access("add", "--carsi", PRODUCT)["services"][0]["id"]
    with desktop(home, env) as ui:
        server.mode = "detail-disappeared"
        expired = access("prepare",sid)
        assert [p for p in server.paths if p != "/favicon.ico"][:3] == [PRESELECT, "/wxds", PORTAL], server.paths
        assert expired["latest"]["error"] == "carsi_session_expired", expired
        assert server.paths.count(DETAIL) == 1 and "/click/17" not in server.paths
        ui.step("access")
        wait_for(lambda: "CARSI 资源访问会话已失效" in ui.view()["access"])
        server.paths.clear()
        server.mode = "reload"
        resumed = access("prepare",sid)
        assert resumed["prepared"] and server.paths.count(PORTAL) == 2, resumed
        assert server.paths.count("/click/17") == 1
        paths = server.paths
        paths.clear()
        server.mode = "marked-detail"
        resumed = access("prepare",sid)
        assert resumed["latest"]["outcome"] == "Opened" and paths.count(DETAIL) == 2, (resumed, paths)
        assert "/premature-click" not in paths and paths.count("/click/17") == 1, paths
        # A previous visit established the actual destination. The portal is
        # still healthy when the publisher asks us to wait.
        server.mode = "limited"
        limited = access("prepare", sid)
        assert "429" in limited["latest"]["error"] and limited["page"] == resumed["page"], limited
        paths.clear()
        server.mode = "popup"
        expired = access("prepare", sid, "--timeout", "1")
        assert DETAIL in paths and "/click/17" not in paths, paths
        assert expired["latest"]["outcome"] == "TimedOut" and expired["page"] == resumed["page"], expired
        cancelled = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: paths.count(DETAIL) == 2)
        access("cancel", cancelled)
        assert access("wait", cancelled)["latest"]["outcome"] == "Cancelled"
        assert "/click/17" not in paths
        server.mode = "expire-wait"
        changed = access("prepare", sid)
        assert changed["latest"]["reason"] == "carsi_session_expired", changed
        assert "/click/17" not in paths
        server.mode = "popup"
        opened = access("prepare", sid)
        assert opened["latest"]["outcome"] == "Opened" and paths.count("/click/17") == 1
        assert server.clicked >= server.until
        # Another page observes a portal cooldown after the detail is loaded.
        paths.clear()
        server.mode = "portal-limit"
        busy = access("add", "--direct", f"http://entry.test:{server.server_port}/busy")["services"][-1]["id"]
        attempt = access("prepare", sid, "--background")["latest"]["id"]
        wait_for(lambda: "/release" in paths)
        try:
            assert "503" in access("prepare", busy)["latest"]["error"]
        finally:
            server.release.set()
        assert access("wait", attempt)["latest"]["outcome"] == "Opened"
        assert paths.count("/click/17") == 1 and server.clicked >= server.until
        server.release.clear()
        server.paths.clear()
        server.mode = "first"
        ui.step("refresh-access")
        wait_for(lambda: "目标已打开" in ui.view()["access"])
        ui.step("prepare-service")
        wait_for(lambda: "/idp/profile/verify" in server.paths)
        wait_for(lambda: ui.view()["requests"])
        pending = access("status",sid)["latest"]
        request, = pending["interventions"]
        assert not request["presented"]
        server.release.set()
        completed = access("wait", pending["id"])
        assert completed["prepared"] and completed["latest"]["outcome"] == "Opened", completed
        assert completed["latest"]["id"] == pending["id"]
        assert server.paths.count("/Shibboleth.sso/Login") == server.paths.count("/click/17") == 1
        assert server.paths.count(PRESELECT) == 1 and server.paths.count(LOGIN) == 2
        assert {"stage":"waiting", "evidence":"challenge_header", "status":403} in completed["latest"]["access"]
        wait_for(lambda: "目标已打开" in ui.view()["access"] and not ui.view()["requests"])
        server.paths.clear()
        server.mode = "late-race"
        server.release.clear()
        pending = access("prepare", sid, "--background")["latest"]
        wait_for(lambda: access("progress", pending["id"])["latest"].get("interventions"))
        server.release.set()
        raced = access("wait", pending["id"])
        assert "多个访问目标" in raced["latest"].get("error", ""), raced
        assert raced["page"] == completed["page"] and server.paths.count("/click/17") == 1
        assert server.paths.count("/articles/verification") == 1 and "/articles" in server.paths
        for mode, code in [("mismatch", "invalid_detail"), ("absent", "resource_response_damaged"),
                           ("redirect-detail", "invalid_detail"), ("xhr", "carsi_session_expired"), ("late", "carsi_session_expired"),
                           ("filter", "carsi_session_expired"), ("detail", "carsi_session_expired"),
                           ("near", "resource_response_damaged"), ("foreign", "resource_response_damaged"),
                           ("html", "resource_response_damaged"), ("multiple","ambiguous_resource"), ("missing","resource_not_found"),
                           ("unsafe","invalid_detail"), ("damaged","resource_response_damaged"),
                           ("blank","resource_uninitialized"), ("broken-script","resource_uninitialized"),
                           ("pending","resource_request_incomplete")]:
            server.paths.clear()
            server.mode = mode
            status = access("prepare", sid)
            assert code in status["latest"].get("error", ""), (mode, status)
            if mode in ("blank", "broken-script"):
                assert "/vendor.js" in server.paths and not any(p.startswith(LOOKUP) for p in server.paths)
            assert (DETAIL in server.paths) == (mode in ("detail", "redirect-detail")) and "/click/17" not in server.paths
            if mode == "mismatch":
                assert DETAIL.replace("17", "88") not in server.paths
            assert [p for p in server.paths if p.startswith("/Shibboleth.sso/")] == [PRESELECT]
            assert server.paths.count(PORTAL) == 1
        server.mode = "same"
        server.paths.clear()
        opened = access("prepare", sid)
        assert opened["prepared"] and opened["latest"]["outcome"] == "Opened", opened
        assert opened["latest"]["target_page_id"] == opened["page"]["id"]
        assert opened["page"]["original_document"]
        wait_for(lambda: ui.view()["tabs"] == ["Publication"])
        paths = server.paths
        assert paths.count(PORTAL) == paths.count(DETAIL) == paths.count("/articles") == 1, paths
        assert paths.count("/click/17") == 1 and "/premature" not in paths
        assert "/fade" + PORTAL in paths and "/fade" + urlsplit(DETAIL).path in paths, paths
        assert [parse_qs(urlsplit(path).query, keep_blank_values=True)["searchKey"][0]
                for path in paths if path.startswith(LOOKUP+"?isShowAll=y")] == ["other","", "other", PRODUCT]
        for mode in ("popup", "race", "unknown"):
            paths.clear()
            server.mode = mode
            report = access("prepare", sid)
            assert paths.count("/click/17") == 1, paths
            latest = report["latest"]
            if mode == "popup":
                assert latest["outcome"] == "Opened" and latest["target_page_id"] != opened["page"]["id"], report
                assert latest["target_page_id"] == report["page"]["id"] and paths.count("/articles") == 1
                opened = report
            else:
                assert latest["outcome"] == "Failed" and report["page"] == opened["page"], report
                assert ("多个" if mode == "race" else "无法确认") in latest["error"], latest
            wait_for(lambda: ui.view()["tabs"] == ["Publication"])
        ui.step("edit-credentials")
        wait_for(lambda: "未保存" in ui.view()["access"])
        ui.step("sample-account")
        ui.step("save-credentials")
        wait_for(lambda: "已保存" in ui.view()["access"])
        for mode in ("cas", "denied"):
            server.release.clear()
            server.paths.clear()
            server.valid = False
            server.mode = mode
            if mode == "denied":
                next_id = access("add", "--carsi", "NATURE")["services"][-1]["id"]
                direct = access("add", "--direct", f"http://entry.test:{server.server_port}/direct")["services"][-1]["id"]
                batch = access("prepare", sid, next_id, direct, "--timeout", "10")
                first, skipped, independent = batch["items"]
                assert batch["settled"] and first["prepared"]
                assert "未发起" in skipped["latest"]["error"] and "institution_credentials_rejected" in skipped["latest"]["error"]
                assert first["latest"]["reason"] == skipped["latest"]["reason"] == "institution_credentials_rejected"
                assert first["latest"]["dispatched"] and not skipped["latest"]["dispatched"]
                assert not any(p.startswith("/saml/login") for p in server.paths)
                assert independent["prepared"] and server.paths.count("/direct") == 1
                result = first["latest"]
            else:
                result = access("prepare", sid, "--timeout", "10")["latest"]
            assert server.valid and server.paths.count("/authserver/login") == 2
            assert server.paths.count(PRESELECT) == 1 and LOGIN not in server.paths
            assert "/Shibboleth.sso/Login" not in server.paths
            if mode == "cas":
                assert result["outcome"] == "Opened" and server.paths.count("/click/17") == 1
            else:
                assert result.get("error") == "institution_credentials_rejected"
                assert "/click/17" not in server.paths
        ui.step("exit")
        assert ui.app.wait(timeout=10) == 0


if __name__ == "__main__":
    with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as folder:
        site.paths = []
        site.mode = "same"
        site.release = threading.Event()
        threading.Thread(target=site.serve_forever, daemon=True).start()
        try:
            visit(Path(folder), site)
        finally:
            site.shutdown()
    print("PASS", EVIDENCE)
