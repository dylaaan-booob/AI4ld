"""Build the OpenAlex Sources SQLite artifact. Uses only Python 3.9+ standard library modules."""
import argparse
from contextlib import closing
from datetime import date
import gzip
import hashlib
import json
import os
import platform
from pathlib import Path
import re
import sqlite3
import tempfile
import unicodedata


ROOT = Path(__file__).resolve().parent


def fingerprint(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        while block := stream.read(256 * 1024):
            digest.update(block)
    return {"bytes": path.stat().st_size, "sha256": digest.hexdigest()}


def valid_issn(number):
    if number == "0000-0000" or not re.fullmatch("[0-9]{4}-[0-9]{3}[0-9X]", number):
        return False
    values = (10 if c == "X" else int(c) for c in number if c != "-")
    return sum(v * (8 - i) for i, v in enumerate(values)) % 11 == 0


def clean(value):
    if isinstance(value, str) and value.strip():
        return value.strip()


def project_row(raw):
    def identity(field):
        if value := clean(raw.get(field)):
            return value.removeprefix("https://openalex.org/")

    def number(value):
        formatted = (clean(value) or "").upper()
        if len(formatted) == 8:
            formatted = formatted[:4] + "-" + formatted[4:]
        if valid_issn(formatted):
            return formatted

    def values(field):
        data = raw.get(field)
        if data is not None and not isinstance(data, list):
            raise ValueError(f"Invalid array: {field}")
        return data or []

    sid = identity("id")
    kind, title = clean(raw.get("type")), clean(raw.get("display_name"))
    if not (sid and re.fullmatch("S[1-9][0-9]*", sid) and kind and title):
        raise ValueError(f"Source identity, type or title missing: {sid}")
    linking = number(raw.get("issn_l"))
    numbers = {number(value) for value in values("issn")}
    return {
        "id": sid, "type": kind, "title": title, "issn_l": linking,
        "issns": sorted(numbers - {None}),
        "aliases": sorted({clean(v) for v in values("alternate_titles")} - {None}),
        "abbreviation": clean(raw.get("abbreviated_title")),
        "host_id": identity("host_organization"), "host_name": clean(raw.get("host_organization_name")),
    }


def project(cache, inputs, inventory, review):
    sources = {}
    for name, count, expected in inventory:
        path = cache / name
        if fingerprint(path) != expected:
            raise ValueError(f"Unverified partition: {name}")
        before = len(sources)
        with gzip.open(path) as raw:
            for line in raw:
                source = project_row(json.loads(line))
                sid = source["id"]
                if sid in sources:
                    raise ValueError(f"Duplicate OpenAlex Source: {sid}")
                sources[sid] = source
        if len(sources) - before != count:
            raise ValueError(f"Wrong record count: {name}")
    with tempfile.NamedTemporaryFile(dir=inputs) as f:
        with gzip.GzipFile(filename="", mode="wb", fileobj=f, mtime=0, compresslevel=9) as out:
            for sid in sorted(sources):
                line = json.dumps(sources[sid], separators=(",", ":"), ensure_ascii=False)
                out.write((line + "\n").encode())
        f.flush()
        measured = fingerprint(Path(f.name))
        if measured != review["inputs"].get("sources.jsonl.gz", measured):
            raise ValueError(f"Projection differs from reviewed edition: {measured}")
        os.link(f.name, inputs / "sources.jsonl.gz")
    return measured


def index_sources(db, projection):
    def rows():
        with gzip.open(projection) as stream:
            for line in stream:
                yield json.loads(line)

    def publisher(item):
        # Institutional hosts (I...) do not establish publication by that institution.
        if re.fullmatch("P[1-9][0-9]*", item["host_id"] or ""):
            return item["host_name"]

    names = sorted(set(filter(None, map(publisher, rows()))))
    ids = {name: i for i, name in enumerate(names, start=1)}
    db.executemany("INSERT INTO publishers (name,id) VALUES (?,?)", ids.items())
    for source in rows():
        if (not re.fullmatch("S[1-9][0-9]*", source["id"])
                or not source["title"].strip() or not source["type"].strip()
                or any(not name.strip() for name in source["aliases"])
                or not all(map(valid_issn, source["issns"]))
                or source["issn_l"] is not None and not valid_issn(source["issn_l"])):
            raise ValueError(f"Invalid source or ISSN relationship: {source['id']}")
        sid = int(source["id"][1:])
        db.execute("INSERT INTO sources VALUES (?, ?, ?, ?, ?)",
                   (sid, source["type"], source["title"], source["issn_l"], ids.get(publisher(source))))
        db.executemany("INSERT INTO identifiers VALUES (?, ?)", ((n, sid) for n in source["issns"]))
        other = [(sid, "alias", name) for name in source["aliases"]]
        if short := source["abbreviation"]:
            other.append((sid, "abbreviation", short))
        db.executemany("INSERT INTO aliases VALUES (?, ?, ?)", other)
        titles = [source["title"], *(entry[2] for entry in other)]
        keys = {" ".join(unicodedata.normalize("NFKC", s).casefold().split()) for s in titles}
        db.executemany("INSERT INTO name_keys VALUES (?, ?)", ((name, sid) for name in sorted(keys)))


def verify_inputs(inputs, review, *, projecting=False):
    for name in ("sources.jsonl.gz", "sources-manifest.json", "partition-sha256.json", "LICENSE-OpenAlex.txt"):
        if projecting and name == "sources.jsonl.gz":
            continue
        if fingerprint(inputs / name) != review["inputs"][name]:
            raise ValueError(f"Unverified input: {name}")


def verify_snapshot(inputs, manifest, review):
    upstream = json.loads((inputs / "sources-manifest.json").read_bytes())
    hashes = json.loads((inputs / "partition-sha256.json").read_bytes())
    snapshot = review["snapshot"]
    if (manifest["dataset_id"] != "openalex-source-registry"
            or manifest["format"] != "allfold-openalex-sources-v2"
            or manifest["license"] != "CC0-1.0"
            or (upstream["entity"], upstream["format"]) != ("sources", "jsonl")
            or date.fromisoformat(upstream["date"]).isoformat() != manifest["release"]):
        raise ValueError("Wrong dataset, format, edition or license")

    records = size = 0
    inventory = []
    for part in upstream["files"]:
        name = part["url"].removeprefix("s3://openalex/")
        digest = hashes.pop(name, "")
        if (name == part["url"] or not re.fullmatch(
                r"data/jsonl/sources/updated_date=[0-9]{4}-[0-9]{2}-[0-9]{2}/part_[0-9]+[.]gz", name)
                or not re.fullmatch("[a-f0-9]{64}", digest)):
            raise ValueError(f"Unexpected partition or hash: {name}")
        count, length = part["meta"]["record_count"], part["meta"]["content_length"]
        if type(count) is not int or type(length) is not int or count < 0 or length <= 0:
            raise ValueError(f"Invalid partition totals: {name}")
        inventory.append((name, count, {"bytes": length, "sha256": digest}))
        records += count
        size += length
    if (hashes or len(upstream["files"]) != snapshot["partitions"]
            or not size == upstream["content_length"] == snapshot["compressed_bytes"]
            or not records == upstream["record_count"] == manifest["rows"]["sources"]):
        raise ValueError("OpenAlex partition inventory does not match edition")
    return inventory


def audit(db):
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)] or db.execute("PRAGMA foreign_key_check").fetchone():
        raise ValueError("Registry integrity check failed")

    def scalar(sql):
        return db.execute(sql).fetchone()[0]

    if scalar("PRAGMA application_id") != 0x41464A52 or scalar("PRAGMA user_version") != 2:
        raise ValueError("Wrong format")
    tables = ("sources", "identifiers", "publishers", "aliases", "name_keys")
    counts = {table: scalar(f"SELECT count(*) FROM {table}") for table in tables}
    review = {
        "source_types": dict(db.execute("SELECT type,count(*) FROM sources GROUP BY type")),
        "sources_without_issn": dict(db.execute("""
            SELECT type, sum(NOT EXISTS (SELECT 1 FROM identifiers WHERE source_id=sources.id))
            FROM sources GROUP BY type""")),
        "relations": {
            "issn_l": scalar("SELECT count(issn_l) FROM sources"),
            "shared_issns": scalar("SELECT count(*) FROM (SELECT issn FROM identifiers GROUP BY issn HAVING count(*) > 1)"),
            "published_by": scalar("SELECT count(publisher_id) FROM sources"),
            "abbreviations": scalar("SELECT count(*) FROM aliases WHERE role='abbreviation'"),
        },
        "build": {
            "python": platform.python_version(), "sqlite": sqlite3.sqlite_version,
            "unicode": unicodedata.unidata_version, "page_size": scalar("PRAGMA page_size"),
        },
    }
    return counts, review


def build(inputs, output, edition, candidate, cache):
    manifest = json.loads((edition / "manifest.json").read_bytes())
    review = json.loads((edition / "review.json").read_bytes())
    if candidate and output.exists():
        raise FileExistsError(output)
    verify_inputs(inputs, review, projecting=cache is not None)
    inventory = verify_snapshot(inputs, manifest, review)
    if cache is not None:
        return project(cache, inputs, inventory, review)
    metadata = {
        "upstream": "OpenAlex", "upstream_entity": "sources", "snapshot_date": manifest["release"],
        "format": manifest["format"], "layout": "compact", "normalization": "NFKC+casefold+whitespace",
        "license": manifest["license"], "license_url": review["license_url"],
        "unicode_version": unicodedata.unidata_version, "manifest_url": review["manifest_url"],
        "manifest_sha256": review["inputs"]["sources-manifest.json"]["sha256"],
        "projection_sha256": review["inputs"]["sources.jsonl.gz"]["sha256"],
    }
    with tempfile.TemporaryDirectory(dir=output.parent) as workdir:
        path = Path(workdir) / "registry.sqlite"
        with closing(sqlite3.connect(path)) as db:
            db.executescript("PRAGMA page_size=4096; PRAGMA application_id=1095125586; "
                             "PRAGMA user_version=2; PRAGMA foreign_keys=ON;")
            db.executescript((ROOT / "v2.sql").read_text())
            db.executemany("INSERT INTO metadata VALUES (?, ?)", sorted(metadata.items()))
            index_sources(db, inputs / "sources.jsonl.gz")
            db.commit()
            db.execute("VACUUM")
            counts, observations = audit(db)
            if counts["sources"] != manifest["rows"]["sources"]:
                raise ValueError("Projection and snapshot source counts differ")
        verify_inputs(inputs, review)
        artifact = fingerprint(path)
        measured = manifest | artifact | {"rows": counts}
        if candidate:
            os.link(path, output)
            return {"manifest": measured, "review": review | observations}
        if measured != manifest or review != review | observations:
            raise ValueError(f"Build differs from reviewed edition: {measured}, {observations}")
        os.replace(path, output)
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("--edition", type=Path, default=ROOT / "2026-10-14")
    outputs = parser.add_mutually_exclusive_group(required=True)
    outputs.add_argument("--project", type=Path, metavar="PARTITIONS")
    outputs.add_argument("--output", type=Path)
    outputs.add_argument("--candidate", type=Path)
    args = parser.parse_args()
    result = build(args.inputs, args.output or args.candidate, args.edition, args.candidate is not None, args.project)
    print(json.dumps(result, indent=2))
