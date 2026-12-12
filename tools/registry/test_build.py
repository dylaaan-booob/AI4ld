"""Maintainer acceptance. Pass the verified 2026-10-14 input directory in OPENALEX_INPUTS."""
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parent


class Rebuild(unittest.TestCase):
    def test_project_checks_real_partition_bytes_and_keeps_unnumbered_sources(self):
        with tempfile.TemporaryDirectory() as tmp:
            inputs = Path(tmp)
            edition = inputs / "edition"
            shutil.copytree(ROOT / "2026-10-14", edition)
            shutil.copy(Path(os.environ["OPENALEX_INPUTS"]) / "LICENSE-OpenAlex.txt", inputs)
            name = "data/jsonl/sources/updated_date=2026-10-14/part_0000.gz"
            raw = inputs / name
            raw.parent.mkdir(parents=True)
            with gzip.open(raw, "wt") as f:
                for item in [
                    {"id": "https://openalex.org/S137773608", "type": "journal", "display_name": "Nature",
                     "issn_l": "0028-0836", "issn": ["14764687", "0028-0836"], "host_organization": "https://openalex.org/P1",
                     "host_organization_name": "Nature Portfolio", "alternate_titles": ["Example"], "abbreviated_title": "Nat."},
                    {"id": "S100000117", "type": "journal", "display_name": "Progress in Psychobiology and Physiological Psychology",
                     "issn_l": "2698-6752", "issn": ["0000-0000", "147-64687", "0028-0835", "1476--4687"]},
                ]:
                    print(json.dumps(item), file=f)
            meta = {"record_count": 2, "content_length": raw.stat().st_size}
            upstream = {"date": "2026-10-14", "format": "jsonl", "entity": "sources", **meta,
                        "files": [{"url": f"s3://openalex/{name}", "meta": meta}]}
            (inputs / "sources-manifest.json").write_text(json.dumps(upstream))
            hashes = {name: hashlib.sha256(raw.read_bytes()).hexdigest()}
            (inputs / "partition-sha256.json").write_text(json.dumps(hashes))
            review = json.loads((edition / "review.json").read_bytes())
            review["inputs"].pop("sources.jsonl.gz")
            review["snapshot"].update(partitions=1, compressed_bytes=meta["content_length"])
            for filename in review["inputs"]:
                file = inputs / filename
                review["inputs"][filename] = {"bytes": file.stat().st_size, "sha256": hashlib.sha256(file.read_bytes()).hexdigest()}
            (edition / "review.json").write_text(json.dumps(review))
            manifest = json.loads((edition / "manifest.json").read_bytes())
            manifest["rows"]["sources"] = 2
            (edition / "manifest.json").write_text(json.dumps(manifest))
            command = [sys.executable, ROOT / "build.py", inputs, "--edition", edition, "--project", inputs]
            projection = inputs / "sources.jsonl.gz"
            contents = raw.read_bytes()
            raw.write_bytes(contents[:-1] + b"x")
            self.assertIn(b"part_0000.gz", subprocess.run(command, capture_output=True).stderr)
            self.assertFalse(projection.exists())
            raw.write_bytes(contents)
            digest = subprocess.run(command, check=True, stdout=subprocess.PIPE)
            review["inputs"]["sources.jsonl.gz"] = json.loads(digest.stdout)
            (edition / "review.json").write_text(json.dumps(review))
            with gzip.open(projection) as f:
                first, second = map(json.loads, f)
            self.assertEqual(first["issns"], [])
            self.assertEqual(first["issn_l"], "2698-6752")
            self.assertEqual(second, {"id": "S137773608", "type": "journal", "title": "Nature",
                                      "issns": ["0028-0836", "1476-4687"], "issn_l": "0028-0836",
                                      "host_id": "P1", "host_name": "Nature Portfolio",
                                      "aliases": ["Example"], "abbreviation": "Nat."})

            candidate = inputs / "candidate.sqlite"
            result = subprocess.run([*command[:-2], "--candidate", candidate], check=True, stdout=subprocess.PIPE)
            report = json.loads(result.stdout)
            self.assertEqual(report["review"]["relations"]["issn_l"], 2)
            self.assertEqual(report["manifest"]["rows"]["identifiers"], 2)

    def test_bad_input_cannot_replace_a_previous_artifact(self):
        with tempfile.TemporaryDirectory() as tmp:
            inputs = Path(tmp) / "inputs"
            shutil.copytree(os.environ["OPENALEX_INPUTS"], inputs)
            bad = inputs / "partition-sha256.json"
            bad.write_bytes(b"{}")
            artifact = Path(tmp) / "registry.sqlite"
            artifact.write_bytes(b"previous")
            result = subprocess.run([sys.executable, ROOT / "build.py", inputs, "--output", artifact],
                                    capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"partition-sha256.json", result.stderr)
            self.assertFalse(result.stdout)
            self.assertEqual(artifact.read_bytes(), b"previous")

    def test_review_requires_complete_consistent_partition_inventory(self):
        with tempfile.TemporaryDirectory() as tmp:
            inputs = Path(tmp) / "inputs"
            edition = Path(tmp) / "edition"
            shutil.copytree(os.environ["OPENALEX_INPUTS"], inputs)
            shutil.copytree(ROOT / "2026-10-14", edition)
            upstream = inputs / "sources-manifest.json"
            data = json.loads(upstream.read_bytes())
            data["files"][0]["meta"]["record_count"] += 1
            upstream.write_text(json.dumps(data))
            receipt = edition / "review.json"
            review = json.loads(receipt.read_bytes())
            review["inputs"][upstream.name] = {
                "sha256": hashlib.sha256(upstream.read_bytes()).hexdigest(), "bytes": upstream.stat().st_size,
            }
            receipt.write_text(json.dumps(review))
            artifact = Path(tmp) / "registry.sqlite"
            result = subprocess.run([sys.executable, ROOT / "build.py", inputs,
                                     "--edition", edition, "--candidate", artifact], capture_output=True)
            self.assertIn(b"partition inventory", result.stderr)
            self.assertFalse(artifact.exists())

    def test_candidate_reports_relationship_counts_but_cannot_replace_a_release(self):
        with tempfile.TemporaryDirectory() as tmp:
            artifact = Path(tmp) / "candidate.sqlite"
            command = [sys.executable, ROOT / "build.py", os.environ["OPENALEX_INPUTS"], "--candidate", artifact]
            result = subprocess.run(command, check=True, stdout=subprocess.PIPE)
            report = json.loads(result.stdout)
            self.assertEqual(report["manifest"]["rows"], {
                "sources": 268629, "identifiers": 269334, "publishers": 10098,
                "aliases": 124108, "name_keys": 385909,
            })
            self.assertEqual(report["review"]["source_types"]["journal"], 217114)
            self.assertEqual(report["review"]["sources_without_issn"]["journal"], 48119)
            self.assertEqual(report["review"]["relations"]["issn_l"], 176917)
            self.assertEqual(report["review"]["relations"]["shared_issns"], 1)
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)

    def test_fixed_projection_reproduces_reviewed_sqlite_and_public_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            artifact = Path(tmp) / "registry.sqlite"
            result = subprocess.run(
                [sys.executable, ROOT / "build.py", os.environ["OPENALEX_INPUTS"], "--output", artifact],
                check=True, stdout=subprocess.PIPE,
            )
            self.assertEqual(artifact.stat().st_size, 56_803_328)
            self.assertEqual(hashlib.sha256(artifact.read_bytes()).hexdigest(),
                             "120d1d55de9c8fb53e93fa2b138d58214e2cb90c44528cd866c3d6412899899d")
            self.assertEqual(json.loads(result.stdout), json.loads((ROOT / "2026-10-14/manifest.json").read_bytes()))


if __name__ == "__main__":
    unittest.main()
