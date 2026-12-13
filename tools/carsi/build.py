"""Rebuild the pinned runtime projection. Optional --pages rechecks the official names."""
import argparse
import csv
import io
import json
import sqlite3
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
OUTPUT = HERE.parents[1] / "crates/ai4ld-core/src/access"
PIN = "336f47f2f9a5bafd78cd9063f9954102c80ec792"
# These and only these changes in SPList were reviewed against the baseline.
EXCEPTIONS = {
    "相干光量子计算云平台": ("相干光量子计算云平台", "专用量子计算云平台"),
    "HBN中国社会科学研究数据库": ("SSD.HARBORN.CN", "CSSD.HARBORN.CN"),
    "浙商大AI马克思": ("/CHATDEEPSEEK/", "/CHAT/"),
}


def official(path):
    text = path.read_text(encoding="utf-8").split("var SPList=", 1)[1]
    rows, _ = json.JSONDecoder().raw_decode(text)
    by_key = {r["searchStr"]: r["production"] for r in rows}
    if len(by_key) != len(rows):
        raise ValueError(f"Ambiguous SPList in {path}")
    return by_key


def reviewed_names(pages, rows):
    zh = official(pages / "SPlist.html")
    en = official(pages / "SPlist_en.html")
    if zh.keys() != en.keys():
        raise ValueError("Official lists differ")
    for production, search, *_ in rows:
        key = search
        if production in EXCEPTIONS:
            key = search.replace(*EXCEPTIONS[production])
        if zh[key] != ("专用量子计算云平台" if production == "相干光量子计算云平台" else production):
            raise ValueError(f"Chinese production mismatch for {production}")
        if not search.startswith(en[key].upper() + "-" + production + "-"):
            raise ValueError(f"English production mismatch for {production}")
        yield production, en[key].strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("allfold", type=Path)
    parser.add_argument("--pages", type=Path)
    args = parser.parse_args()

    def blob(path):
        return subprocess.check_output(["git", "-C", args.allfold, "show", PIN + ":" + path])

    institutions = blob("frontend/ui/carsi-institutions.json")
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "catalog.sqlite"
        path.write_bytes(blob("src/allfold/application/carsi-catalog.sqlite"))
        db = sqlite3.connect(path)
        try:
            rows = db.execute("SELECT production, searchStr, url, wayfless_url_template, "
                              "unavailable_reason FROM resources ORDER BY rowid").fetchall()
        finally:
            db.close()
    evidence = HERE / "names.csv"
    if args.pages:
        stream = io.StringIO()
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["production", "official_en"])
        writer.writerows(reviewed_names(args.pages, rows))
        if evidence.exists() and evidence.read_bytes() != stream.getvalue().encode():
            raise ValueError("New official names require manual review")
        evidence.write_bytes(stream.getvalue().encode())
    with evidence.open(encoding="utf-8", newline="") as file:
        names = {r["production"]: r["official_en"] for r in csv.DictReader(file)}
    if len(rows) != 362 or len(names) != len(rows):
        raise ValueError("Incomplete catalog")
    products = []
    for production, search, url, template, reason in rows:
        name = names[production]
        prefix, found, _ = search.partition("-" + production + "-")
        if not found or prefix.strip() != name.upper():
            raise ValueError(f"Unverified name for {production}")
        if name in {"无", "https://academic.oup.com/oxford-law-pro"}:
            name = production
        if not name or "://" in name or name.startswith("www."):
            raise ValueError(f"Invalid product name for {production}")
        products.append(dict(production=production, product_name=name, url=url.strip(),
                             wayfless_url_template=template, unavailable_reason=reason))
    (OUTPUT / "products.json").write_text("[\n" + ",\n".join(
        json.dumps(p, ensure_ascii=False) for p in products) + "\n]\n", encoding="utf-8")
    (OUTPUT / "institutions.json").write_bytes(institutions)


if __name__ == "__main__":
    main()
