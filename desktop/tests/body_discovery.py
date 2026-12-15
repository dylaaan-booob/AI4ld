"""Official CLI, controlled PMLR observation and real CEF loopback transfers."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import signal
import subprocess
import tempfile
import threading
import time

from browser import DESKTOP, CALLER, EVIDENCE, TEMP_ROOT, desktop, wait_for
from session import offline_cli

ARTICLE = "/https/proceedings.mlr.press/v300/hirose26a.html"
VOLUME = "/https/raw.githubusercontent.com/mlresearch/v300/main/assets/hirose26a/hirose26a.pdf"
PUBLISHER = "/https/proceedings.mlr.press/v300/hirose26a/hirose26a.pdf"
PDF = b"%PDF-"
MANUSCRIPT = (DESKTOP.parent / "crates/ai4ld-cli/tests/material/manuscript.pdf").read_bytes()


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == ARTICLE:
            self.server.started.set()
            assert self.server.resume.wait(30)
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b"<title>Proceedings</title>")
            return
        if self.path.endswith("/favicon.ico"):
            self.send_error(404)
            return
        self.server.requests.append((self.command, self.path))
        if self.path == VOLUME and self.server.redirect:
            self.send_response(302)
            self.send_header("Location", self.server.redirect)
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            return
        if self.path == self.server.hold:
            self.server.received.set()
            assert self.server.send_body.wait(20)
        mode = self.server.mode if self.path == VOLUME else "normal"
        if mode == "forbidden":
            self.send_error(403)
            return
        data = MANUSCRIPT if self.path == PUBLISHER else PDF
        self.send_response(206 if mode.startswith("bytes") else 200)
        self.send_header("Cache-Control", "no-store")
        if mode.startswith("bytes"):
            self.send_header("Content-Range", mode)
        if mode == "short":
            self.send_header("Content-Length", "100")
        self.end_headers()
        self.wfile.write(data[:2])
        self.wfile.flush()
        time.sleep(.1)
        self.wfile.write(data[2:])

    do_HEAD = do_GET


def exercise(home, server):
    (home / "AI4LD_DESKTOP_SAMPLE").touch()
    env = dict(PATH="/usr/bin:/bin", HOME=home, CFFIXED_USER_HOME=home, TMPDIR=home,
               AI4LD_TEST_URL=f"http://127.0.0.1:{server.server_port}/unused",
               AI4LD_TEST_PDF_PORT=str(server.server_port))
    read, query = offline_cli(home, env)
    session = query("search", "session", "create")["session_id"]
    subprocess.run([CALLER, "--ignored", "--exact", "session_research"], cwd=home,
                   env={**env, "AI4LD_SAMPLE_SESSION": session, "AI4LD_SAMPLE_PMLR": "1"},
                   check=True, timeout=15)
    candidate = query("search", "candidates", session)[0]["candidate_id"]
    with desktop(home, env) as ui:
        assert not ui.view()["tabs"]
        selection = query("search", "select", session, candidate)[0]
        paper = selection["paper_id"]
        detail = query("library", "show", paper, "--abstract")
        assert detail["primary_identity"] == {"pmlr": "pmlr-v300-hirose26a"}
        assert not detail["bibliography"].get("abstract_text")
        assert server.started.wait(8) and not server.requests
        receipt = query("material", "body", paper)
        result = query("material", "wait", receipt["acquisition_id"])
        print(result, server.requests)
        assert result["state"] == "succeeded" and result["writer_closed"]
        assert server.requests == [("GET", VOLUME)]
        body = result["material"]
        assert Path(body["path"]).read_bytes() == PDF
        assert body["source"] == "https://raw.githubusercontent.com"
        assert body["version"] == "publishedVersion"
        assert result["attempts"][0]["rule"] == "R036"
        server.resume.set()
        query("completion", "wait", selection["completion_id"])
        assert query("material", "list", paper)["items"] == [body]
        assert server.requests == [("GET", VOLUME)]
        assert body["version_evidence"]["version_of_record"]
        assert query("material", "body", paper, "--wait") == body
        assert server.requests == [("GET", VOLUME)]
        server.mode = "forbidden"
        server.hold = PUBLISHER
        server.requests.clear()
        task = query("material", "body", paper, "--replace", body["material_id"], body["original_id"])
        assert server.received.wait(8)
        active = query("material", "status", task["acquisition_id"])
        assert active["fallback"] and active["state"] == "running"
        assert active["attempts"][0]["writer_closed"]
        assert query("material", "list", paper)["items"] == [body]
        assert Path(body["path"]).read_bytes() == PDF
        cli = DESKTOP.parent / "target/debug/ai4ld"
        with subprocess.Popen([cli, "material", "wait", task["acquisition_id"], "--progress"],
                              text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              cwd=home, env=env) as waiting:
            assert json.loads(waiting.stderr.readline())["acquisition_id"] == task["acquisition_id"]
            waiting.send_signal(signal.SIGINT)
            assert waiting.wait(timeout=5) == 1 and "acquisition_interrupted" in waiting.stderr.read()
        for args in [["remove", paper, body["material_id"], body["original_id"]],
                     ["body", paper, "--replace", body["material_id"], body["original_id"]]]:
            failed = subprocess.run([cli, "material", *args], cwd=home, env=env, capture_output=True, timeout=5)
            assert failed.returncode == 1 and json.loads(failed.stderr)["code"] == "material_busy", failed
        (home / "extra").write_text("data")
        supplement = query("material", "import", paper, "supplement", "extra")
        (home / "base").write_text(json.dumps(query("library", "note", "read", paper, "--base")))
        (home / "note").write_text("Reading")
        query("library", "note", "save", paper, "--base", "base", "--proposed", "note")
        server.hold = None
        server.send_body.set()
        second = query("material", "wait", task["acquisition_id"])
        print(second, server.requests)
        assert server.requests == [("GET", VOLUME), ("GET", PUBLISHER)]
        assert second["state"] == "succeeded" and second["fallback"]
        assert [a["status"] for a in second["attempts"]] == [403, 200]
        assert [a["pdf_accepted"] for a in second["attempts"]] == [False, True]
        replacement = second["material"]
        assert replacement["material_id"] == body["material_id"]
        assert replacement["original_id"] != body["original_id"]
        assert replacement["source"] == "https://proceedings.mlr.press"
        assert not Path(body["path"]).exists()
        assert Path(replacement["path"]).read_bytes() == MANUSCRIPT
        assert query("material", "list", paper)["items"] == [replacement, supplement]
        assert query("material", "status", receipt["acquisition_id"]) == result
        for wrong in [
            "raw.githubusercontent.com/mlresearch/v301/main/assets/hirose26a/hirose26a.pdf",
            "raw.githubusercontent.com/mlresearch/v300/main/assets/other/other.pdf",
            "proceedings.mlr.press/v300/hirose26a/supplement.pdf",
            "arxiv.org/pdf/2401.10001?signature=temporary",
        ]:
            server.redirect = "https://" + wrong
            server.requests.clear()
            task = query("material", "body", paper, "--replace",
                         replacement["material_id"], replacement["original_id"])
            done = query("material", "wait", task["acquisition_id"])
            print("wrong terminal", done, server.requests)
            assert server.requests == [("GET", VOLUME), ("GET", "/https/" + wrong),
                                       ("GET", PUBLISHER)]
            assert done["state"] == "succeeded" and len(done["attempts"]) == 2
            assert done["attempts"][0]["failure"]["kind"] == "invalid_body"
            assert "temporary" not in str(done)
            replacement = done["material"]
        server.redirect = None
        for mode in ["bytes 2-6/*", "bytes 0-4/20", "short", "bytes 0-4/5"]:
            server.requests.clear()
            server.mode = mode
            Path(replacement["path"]).unlink()
            repair = query("material", "body", paper, "--repair", replacement["material_id"],
                           replacement["original_id"])
            done = query("material", "wait", repair["acquisition_id"])
            print("repair", mode, done["attempts"])
            first = done["attempts"][0]
            assert first["writer_closed"] and first["bytes"] == 5
            assert first["transfer"] == ("failed" if mode == "short" else "completed")
            assert done["state"] == "succeeded"
            assert done["material"]["material_id"] == replacement["material_id"]
            assert done["material"]["original_id"] != replacement["original_id"]
            replacement = done["material"]
            complete = mode == "bytes 0-4/5"
            assert server.requests == [("GET", VOLUME)] + ([] if complete else [("GET", PUBLISHER)])
            assert Path(replacement["path"]).read_bytes() == (PDF if complete else MANUSCRIPT)

        server.mode = "normal"
        for fault in ["fail-write", "fail-close"]:
            server.requests.clear()
            gate = home / fault
            gate.touch()
            try:
                task = query("material", "body", paper, "--replace",
                             replacement["material_id"], replacement["original_id"])
                done = query("material", "wait", task["acquisition_id"])
                print(fault, done)
                assert done["state"] == "failed" and done["error"]["kind"] == "material_copy_failed"
                assert server.requests == [("GET", VOLUME)]
                assert query("material", "list", paper)["items"] == [replacement, supplement]
            finally:
                gate.unlink()
        for fault in ["publish", "associate", "cleanup", "late", "cancel", "delete"]:
            server.requests.clear()
            gate = home / ("slow-write" if fault == "cancel" else "slow-close")
            gate.with_suffix(".paused").unlink(missing_ok=True)
            gate.touch()
            server.mode = "forbidden" if fault == "delete" else "normal"
            task = query("material", "body", paper, "--replace",
                         replacement["material_id"], replacement["original_id"])["acquisition_id"]
            path = Path(replacement["path"])
            try:
                wait_for(lambda: gate.with_suffix(".paused").exists())
                assert query("material", "status", task)["state"] == "running"
                assert path.read_bytes() == PDF
                if fault in ("publish", "cleanup"):
                    stage, = path.parents[1].glob(".*/output")
                    directory = stage.parent
                    if fault == "publish":
                        directory = directory.with_name(directory.name[1:])
                        directory.mkdir()
                    foreign = directory / "foreign"
                    foreign.write_bytes(b"unrelated")
                if fault == "associate":
                    path.rename(home / "old")
                    path.write_bytes(b"unrelated")
                if fault in ("cancel", "late"):
                    assert query("material", "cancel", task)["accepted"]
                    wait_for(lambda: gate.with_suffix(".cancel").exists())
                if fault == "delete":
                    preview = query("library", "delete-preview", paper)
                    assert preview["acquisitions"][0]["acquisition_id"] == task
                    query("library", "delete", paper, "--authorized-revision", preview["revision"])
                    new = query("search", "select", session, candidate)[0]
                    assert new["paper_id"] != paper
            finally:
                gate.unlink()
            done = query("material", "wait", task)
            print(fault, done)
            assert server.requests == [("GET", VOLUME)]
            if fault == "delete":
                assert done["state"] != "succeeded" and not done["material"]
                assert not query("material", "list", new["paper_id"])["items"]
                query("completion", "cancel", new["completion_id"])
                query("completion", "wait", new["completion_id"])
                break
            if fault in ("publish", "cleanup"):
                assert foreign.read_bytes() == b"unrelated"
            if fault in ("publish", "associate"):
                assert done["state"] == "failed" and done["attempts"][0]["pdf_accepted"]
                if fault == "associate":
                    assert done["error"]["kind"] == "original_changed"
                    assert path.read_bytes() == b"unrelated"
                    (home / "old").replace(path)
                else:
                    assert done["error"]["kind"] == "material_publication_failed"
            elif fault == "cancel":
                assert done["state"] == "cancelled"
            else:
                assert done["state"] == "succeeded" and done["writer_closed"]
                if fault == "cleanup":
                    assert done["warnings"][0]["kind"] == "material_cleanup_failed"
                else:
                    assert done["cancel_requested"]
                replacement = done["material"]
            assert query("material", "list", paper)["items"] == [replacement, supplement]
            assert read("library", "note", "read", paper) == "Reading"
        # The replacement Paper has a new UUID and independent ownership.
        wait_for(lambda: not (home / ".ai4ld/exec.sock").exists())
        server.requests.clear()
        gate = home / "slow-close"
        gate.with_suffix(".paused").unlink(missing_ok=True)
        gate.touch()
        with subprocess.Popen([cli, "--execution-runtime"], cwd=home, env=env, stdout=subprocess.PIPE) as service:
            try:
                assert service.stdout.read(1)
                task = query("material", "body", new["paper_id"])["acquisition_id"]
                wait_for(lambda: gate.with_suffix(".paused").is_file())
                service.kill()
                service.wait(timeout=5)
            finally:
                gate.unlink()
                if service.poll() is None:
                    service.kill()
        lost = query("material", "wait", task)
        print("lost", lost)
        assert lost["state"] == lost["transfer"] == "unconfirmed"
        assert lost["attempts"][0]["transfer"] == "unconfirmed"
        assert not query("material", "list", new["paper_id"])["items"]
        assert server.requests == [("GET", VOLUME)]
        server.mode = "normal"
        server.requests.clear()
        gate.with_suffix(".paused").unlink(missing_ok=True)
        gate.touch()
        try:
            task = query("material", "body", new["paper_id"])["acquisition_id"]
            wait_for(lambda: gate.with_suffix(".paused").is_file())
            wait_for(lambda: query("material", "status", task)["bytes"] == len(PDF))
            ui.app.kill()
            ui.app.wait(timeout=5)
        finally:
            gate.unlink()
        lost = query("material", "wait", task)
        print("host loss", lost)
        attempt, = lost["attempts"]
        assert lost["state"] == lost["transfer"] == "unconfirmed"
        assert attempt["transfer"] == "unconfirmed"
        assert attempt["bytes"] == lost["bytes"] == len(PDF)
        assert not attempt["writer_closed"] and not lost["writer_closed"]
        assert not query("material", "list", new["paper_id"])["items"]
        assert server.requests == [("GET", VOLUME)]
    assert query("material", "status", receipt["acquisition_id"]) == result


with ThreadingHTTPServer(("127.0.0.1", 0), Site) as site, tempfile.TemporaryDirectory(dir=TEMP_ROOT) as root:
    site.requests = []
    site.mode = "normal"
    site.hold = None
    site.received = threading.Event()
    site.send_body = threading.Event()
    site.redirect = None
    site.started = threading.Event()
    site.resume = threading.Event()
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        (Path(root) / "home").mkdir()
        exercise(Path(root) / "home", site)
    finally:
        site.resume.set()
        site.send_body.set()
        site.shutdown()
print("PASS", EVIDENCE)
