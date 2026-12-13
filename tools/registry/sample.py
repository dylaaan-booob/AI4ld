"""Synthetic partition for the Python builder and Rust Registry tests."""
import gzip
import hashlib
import json
from pathlib import Path
import subprocess
import sys


BUILDER = Path(__file__).resolve().with_name("build.py")
PARTITION = "data/jsonl/sources/updated_date=2026-01-01/part_0000.gz"


def prepare(inputs):
    records = [
        {"id": "https://openalex.org/S137773608", "type": "journal", "display_name": "Nature",
         "issn_l": "0028-0836", "issn": ["14764687", "0028-0836"], "host_organization": "https://openalex.org/P1",
         "host_organization_name": "Nature Portfolio", "alternate_titles": ["Example"], "abbreviated_title": "Nat."},
        {"id": "S100000117", "type": "journal", "display_name": "Progress in Psychobiology and Physiological Psychology",
         "issn_l": "0036-8075", "issn": ["0000-0000", "147-64687", "0028-0835", "1476--4687"]},
        {"id": "S7407053284", "type": "journal", "display_name": "ZGD",
         "issn_l": "2698-6752", "issn": ["2698-6752"]},
        {"id": "S7407061930", "type": "journal", "display_name": "Zeitschrift für Geographiedidaktik",
         "issn_l": "2198-4298", "issn": ["2198-4298", "2698-6752"]},
        {"id": "S10", "type": "conference", "display_name": "Proceedings",
         "alternate_titles": ["Ｆormer   Straße"], "host_organization": "https://openalex.org/I1",
         "host_organization_name": "Example University"},
        {"id": "S11", "type": "journal", "display_name": "Zero",
         "issn_l": "0000-0000", "issn": ["0000-0000"]},
        {"id": "S12", "type": "journal", "display_name": "Bad checksum",
         "issn_l": "0028-0835", "issn": ["0028-0835"]},
    ]
    raw = inputs / PARTITION
    raw.parent.mkdir(parents=True)
    with gzip.open(raw, "wt") as stream:
        for item in records:
            print(json.dumps(item), file=stream)
    meta = {"record_count": len(records), "content_length": raw.stat().st_size}
    upstream = {"date": "2026-01-01", "format": "jsonl", "entity": "sources", **meta,
                "files": [{"url": f"s3://openalex/{PARTITION}", "meta": meta}]}
    (inputs / "sources-manifest.json").write_text(json.dumps(upstream))
    hashes = {PARTITION: hashlib.sha256(raw.read_bytes()).hexdigest()}
    (inputs / "partition-sha256.json").write_text(json.dumps(hashes))
    (inputs / "LICENSE-OpenAlex.txt").write_text("Synthetic CC0-1.0 test data\n")
    manifest = {"dataset_id": "openalex-source-registry", "release": upstream["date"], "license": "CC0-1.0",
                "format": "allfold-openalex-sources-v2", "rows": {"sources": len(records)}}
    (inputs / "manifest.json").write_text(json.dumps(manifest))
    review = {"license_url": "https://example.invalid/license", "manifest_url": "https://example.invalid/sources",
              "snapshot": {"partitions": 1, "compressed_bytes": meta["content_length"]}, "inputs": {}}
    for name in ("sources-manifest.json", "partition-sha256.json", "LICENSE-OpenAlex.txt"):
        data = (inputs / name).read_bytes()
        review["inputs"][name] = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
    (inputs / "review.json").write_text(json.dumps(review))


def command(inputs):
    return [sys.executable, "-I", "-B", BUILDER, inputs, "--edition", inputs]


def candidate(inputs):
    projection = subprocess.check_output([*command(inputs), "--project", inputs])
    receipt = inputs / "review.json"
    review = json.loads(receipt.read_bytes())
    review["inputs"]["sources.jsonl.gz"] = json.loads(projection)
    receipt.write_text(json.dumps(review))
    return json.loads(subprocess.check_output([*command(inputs), "--candidate", inputs / "candidate.sqlite"]))


if __name__ == "__main__":
    work = Path(sys.argv[1])
    work.mkdir()
    prepare(work)
    print(json.dumps(candidate(work)["manifest"]))
