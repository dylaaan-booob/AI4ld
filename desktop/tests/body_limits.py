"""Retry-After on the actual publisher request, measured at the server."""
from email.utils import formatdate
from pathlib import Path
import threading
import time

from browser import wait_for

HOST = "/https/journals.sagepub.com/"
ENTRY = HOST + "doi/pdf/10.1234/"
OTHER = "/https/repository.example/bypass.pdf"
PDF = b"%PDF-limits"


def rows(work):
    for name in ("limited", "busy", "short", "bypass", "parallel", "stopped",
                 "hop", "free", "malformed", "unspecified", "ordinary"):
        paths = [HOST + name + ".pdf"]
        if name == "bypass":
            paths.append(OTHER)
        yield work(name, "https://journals.sagepub.com/article",
                   link=[{"URL": "https://" + p[7:], "content-type": "application/pdf"}
                         for p in paths])


def reply(handler):
    site, path = handler.server, handler.path
    status, delay = site.limits[path]
    if path == ENTRY + "short":
        site.waiting.set()
        assert site.release.wait(12)
    site.received[path] = time.monotonic()
    if delay == "date":
        site.until = int(time.time()) + 3
        delay = formatdate(site.until, usegmt=True)
    if path == HOST + "busy.pdf":
        site.busy = time.time()
    handler.send_response(status)
    if status == 302:
        handler.send_header("Location", "https://journals.sagepub.com/hop.pdf")
    if delay:
        handler.send_header("Retry-After", delay)
    handler.send_header("Cache-Control", "no-store")
    handler.end_headers()
    if status == 200:
        handler.wfile.write(PDF)


def exercise(query, site, papers):
    site.received = {}
    site.waiting, site.release = threading.Event(), threading.Event()

    def start(name):
        site.limits.setdefault(ENTRY + name, (200, None))
        site.limits[HOST + name + ".pdf"] = (200, None)
        return query("material", "body", papers[name])["acquisition_id"]

    def finish(task):
        result = query("material", "wait", task)
        assert result["settled"] and result["state"] == "succeeded", result
        assert query("material", "list", result["paper_id"])["items"] == [result["material"]]
        assert Path(result["material"]["path"]).read_bytes() == PDF
        return [a["status"] for a in result["attempts"]]

    for name, status, value in (("malformed", 503, "+60"), ("unspecified", 503, None),
                                ("ordinary", 200, "60")):
        site.limits[ENTRY + name] = (status, value)
        assert finish(start(name)) == ([status, 200] if status == 503 else [200])
    # Retry-After on 302 belongs to that one follow-up.
    site.limits[ENTRY + "hop"] = (302, "2")
    redirect = start("hop")
    wait_for(lambda: ENTRY + "hop" in site.received)
    assert finish(start("free")) == [200]
    assert finish(redirect) == [200]
    until = site.received[ENTRY + "hop"] + 2
    print("302 delay", until, site.received)
    assert site.received[ENTRY + "free"] < until <= site.received[HOST + "hop.pdf"]

    site.limits[ENTRY + "limited"] = (429, "2")
    assert finish(start("limited")) == [429, 200]
    lag = site.received[HOST + "limited.pdf"] - site.received[ENTRY + "limited"]
    print("429 delay", lag)
    assert lag >= 2
    site.limits[ENTRY + "busy"] = (503, "date")
    assert finish(start("busy")) == [503, 200]
    print("503 HTTP date", site.until, site.busy)
    assert site.busy >= site.until

    # The first task is in flight before a different task receives a longer limit.
    site.limits[ENTRY + "short"] = (503, "1")
    short = start("short")
    assert site.waiting.wait(5)
    site.limits[ENTRY + "bypass"] = (429, "5")
    site.limits[OTHER] = (200, None)
    assert finish(start("bypass")) == [429, 200]
    assert HOST + "bypass.pdf" not in site.paths, site.paths
    until = site.received[ENTRY + "bypass"] + 5
    assert site.received[OTHER] < until
    site.release.set()
    parallel = start("parallel")
    stopped = start("stopped")
    wait_for(lambda: query("material", "status", stopped)["attempts"])
    assert query("material", "cancel", stopped)["accepted"]
    result = query("material", "wait", stopped)
    assert result["settled"] and result["state"] == "cancelled" and time.monotonic() < until
    assert result["writer_closed"] and not result["warnings"]
    assert finish(short) == [503, 200] and finish(parallel) == [200]
    print("concurrent requests", until, site.received)
    assert ENTRY + "stopped" not in site.paths
    assert min(site.received[HOST + "short.pdf"], site.received[ENTRY + "parallel"]) >= until
