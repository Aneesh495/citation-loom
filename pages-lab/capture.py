"""Capture a limited, metadata-only native Citation Loom demonstration."""
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(sys.argv[1]).resolve()
OUT = Path(sys.argv[2]).resolve()
REVISION = sys.argv[3]
TOPICS = (
    ("city", "City analogues", 'title:"city analogues"', "2019-10-01",
     "doi:10.1371/journal.pone.0217592", "doi:10.1371/journal.pone.0224120"),
    ("houston", "Houston heat exposure", 'title:houston title:"heat exposure"', "2016-03-01",
     "doi:10.1371/journal.pone.0148890", "doi:10.1371/journal.pone.0151226"),
)
RANKS = ("hybrid", "bm25", "metadata")
HIT_FIELDS = ("id", "title", "authors", "venue", "year", "kind", "sources", "score",
              "lexical_score", "citation_bonus", "recency_bonus", "retraction_penalty",
              "open_access", "retracted", "versions", "incoming")
RECORD_FIELDS = ("title", "kind", "published", "published_year", "venue", "subject",
                 "retracted", "references", "relations")
RECEIPT_FIELDS = ("provider", "source", "raw_sha256", "observed_at", "effective_at", "date_basis")
def select(obj, fields):
    return {key: obj[key] for key in fields if key in obj}

def safe_work(work):
    # Explicit allowlist: never publish indexed excerpts, text or a local corpus.
    return {"id": work["id"], "members": [
        {"key": member["key"], "record": select(member["record"], RECORD_FIELDS),
         "receipt": select(member["receipt"], RECEIPT_FIELDS)}
        for member in work["members"]]}

def run(db, *args, raw=False):
    result = subprocess.run([str(BIN), "--db", str(db), *args], check=True,
                            capture_output=True, text=True, timeout=120)
    return result.stdout if raw else json.loads(result.stdout)

def capture(db):
    loaded = run(db, "demo")
    topics = []
    for key, title, query, cutoff, original, correction in TOPICS:
        series = []
        for name, date in (("before", cutoff), ("current", None)):
            args = ["--as-of", date] if date else []
            runs = {}
            expected = {original} if date else {original, correction}
            for rank in RANKS:
                native = run(db, "search", query, "--rank", rank, *args)
                assert {hit["id"] for hit in native["hits"]} == expected, (key, name, rank)
                assert native["total"] == len(expected)
                runs[rank] = {**select(native, ("head", "as_of", "rank", "total")),
                              "hits": [select(hit, HIT_FIELDS) for hit in native["hits"]]}
            trail = run(db, "trail", original, *args)
            # A correction assertion must change the actual graph across the cutoff.
            assert any(e["from"] == correction and e["to"] == original and e["kind"] == "corrects"
                       for e in trail) == (date is None)
            works = {work_id: safe_work(run(db, "show", work_id, *args))
                     for work_id in sorted(expected)}
            for work in works.values():
                assert work["members"] and all(len(m["receipt"]["raw_sha256"]) == 64
                                                for m in work["members"])
            bib = run(db, "export", *sorted(expected), "--format", "bibtex", *args, raw=True)
            assert bib.strip()
            series.append({"name": name, "date": date, "rankings": runs, "works": works,
                           "trail": trail, "bibtex": bib})
        topics.append({"key": key, "title": title, "query": query, "cutoff": cutoff,
                       "original": original, "correction": correction, "series": series})
    source = hashlib.sha256((ROOT / "fixtures/provider-demo.json").read_bytes()).hexdigest()
    return {"schema": 1, "revision": REVISION, "fixtureSha256": source,
            "inserted": loaded["inserted"], "topics": topics}

def main():
    # Never copy the database, full fixture or runtime into the static artifact.
    with tempfile.TemporaryDirectory() as tmp:
        payload = capture(Path(tmp) / "demo.db")
    OUT.mkdir(parents=True, exist_ok=True)
    for name in ("index.html", "style.css", "app.js"):
        shutil.copyfile(ROOT / "pages-lab" / name, OUT / name)
    (OUT / "dataset.json").write_text(json.dumps(payload, ensure_ascii=False, allow_nan=False) + "\n",
                                     encoding="utf-8")
    print(f"Native metadata capture: {len(payload['topics'])} topics, two dated snapshots each, "
          "three native rank modes, correction edges, source receipts and BibTeX; no indexed text.")

if __name__ == "__main__":
    main()
