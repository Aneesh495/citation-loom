#!/usr/bin/env python3
"""Match incremental and clean index preparation after a bounded update."""
import argparse
import hashlib
import json
import pathlib
import platform
import re
import shutil
import statistics
import subprocess
import tempfile
import time

QUERIES = (
    "quantum hall",
    'venue:"Physical Review Letters" year:1980..1985',
    'title:"delta chamber"',
    'title:"retired chamber"',
    'cites:toy:refresh-04',
    'title:circuit subject:instrumentation',
)
DATE = "2026-12-23"


def encode(data):
    return json.dumps(data, ensure_ascii=False, sort_keys=True).encode()


def fixture(index, title, *, delete=False):
    key = f"toy:refresh-{index:02}"
    record = None if delete else {
        "title": title,
        "kind": "article",
        "authors": [{"name": "Fixture Researcher"}],
        "venue": "Fixture Reports",
        "venue_id": None,
        "subject": "instrumentation",
        "published": DATE,
        "published_year": 2026,
        "access": None,
        "text": None,
        "references": [] if index == 4 else ["toy:refresh-04"],
    }
    event = {
        "schema": 1, "key": key, "action": "delete" if delete else "upsert",
        "receipt": {"provider": "synthetic", "source": "fixture:prepared-refresh-benchmark",
                    "date_basis": "observed", "observed_at": DATE, "effective_at": DATE,
                    "raw_sha256": hashlib.sha256(encode([key, record])).hexdigest()},
    }
    if record is not None:
        event["record"] = record
    return event


def run(binary, db, *args):
    start = time.monotonic_ns()
    proc = subprocess.run([str(binary), "--db", str(db), *map(str, args)],
                          capture_output=True, timeout=180, check=False)
    elapsed = (time.monotonic_ns() - start) / 1_000_000
    if proc.returncode:
        raise RuntimeError(proc.stderr.decode())
    return proc.stdout, elapsed


def value(binary, db, *args):
    raw, elapsed = run(binary, db, *args)
    return json.loads(raw), elapsed


def clone(source, target):
    if platform.system() == "Darwin" and subprocess.run(
        ["cp", "-c", str(source), str(target)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    ).returncode == 0:
        return
    shutil.copyfile(source, target)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path)
    parser.add_argument("ledger", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--source", required=True)
    parser.add_argument("--rounds", type=int, choices=range(1, 5), default=3)
    args = parser.parse_args()
    if not re.fullmatch("[a-f0-9]{40}", args.source):
        parser.error("source must be a full Git commit SHA")
    if args.ledger.stat().st_size > 512 * 1024 * 1024:
        parser.error("benchmark ledger exceeds 512 MiB")
    if any(pathlib.Path(str(args.ledger)+suffix).exists() for suffix in ("-wal", "-shm")):
        parser.error("close the baseline ledger before copying")

    args.output.mkdir(parents=True, exist_ok=True)
    binary = args.binary.resolve()
    report = {
        "schema": 1, "source": args.source, "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "platform": platform.platform(), "cpu": platform.machine(),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "protocol": "serial fresh processes, alternating update and clean preparation, same prepared base",
        "queries": QUERIES, "rounds": args.rounds, "samples": [],
    }
    def save():
        (args.output/"report.json").write_bytes(encode(report)+b"\n")

    initial = [fixture(i, "Retired chamber" if i == 5 else f"Calibrated reference chamber {i}") for i in range(32)]
    update = [fixture(0, "Delta chamber"), fixture(5, "", delete=True), fixture(40, "Delta spectrum circuit")]
    for name, records in (("base-fixture.json", initial), ("update-fixture.json", update)):
        (args.output/name).write_bytes(encode(records)+b"\n")
    with tempfile.TemporaryDirectory(prefix="loom-refresh-", dir=args.output) as temp:
        folder = pathlib.Path(temp)
        base = folder/"base.db"
        clone(args.ledger, base)
        run(binary, base, "ingest", args.output/"base-fixture.json")
        prepared, millis = value(binary, base, "index", "prepare")
        report["base_preparation"] = {"elapsed_ms": millis, "status": prepared}
        save()
        known = {}
        for round_no in range(args.rounds):
            arms = ("incremental", "clean") if round_no % 2 == 0 else ("clean", "incremental")
            for mode in arms:
                candidate = folder / f"{mode}.db"
                clone(base, candidate)
                if mode == "clean":
                    assert value(binary, candidate, "index", "clear")[0]["cleared"]
                ingest, _ = value(binary, candidate, "ingest", args.output/"update-fixture.json")
                result, elapsed = value(binary, candidate, "index", "prepare")
                assert ingest["inserted"] == len(update)
                assert value(binary, candidate, "index", "status")[0] == result
                stats, _ = value(binary, candidate, "stats")
                refresh = result["refresh"]
                assert refresh["reused_works"]+refresh["tokenized_works"] == stats["works"]
                sample = {"round": round_no, "mode": mode,"elapsed_ms": elapsed, "index": result,
                          "ingest": ingest, "stats": stats, "outcomes": []}
                report["samples"].append(sample)
                for query in QUERIES:
                    raw, _ = run(binary, candidate, "search", query, "--limit", "20")
                    outcome = {"query": query,"sha256": hashlib.sha256(raw).hexdigest(),
                               "total": json.loads(raw)["total"]}
                    sample["outcomes"].append(outcome)
                    if known.setdefault(query, outcome) != outcome:
                        save()
                        raise RuntimeError(f"result drift for {query}")
                assert known['title:"delta chamber"']["total"] == 1
                assert known['title:"retired chamber"']["total"] == 0
                if mode == "incremental":
                    assert refresh["base_generation"] == prepared["head"]["generation"]
                    assert refresh["tokenized_works"] == 2
                else:
                    assert refresh["reused_works"] == 0
                save()
                candidate.unlink()
        assert len({encode(sample["stats"]) for sample in report["samples"]}) == 1
    report["timings"] = {
        mode: {
            "median_ms": statistics.median(x["elapsed_ms"] for x in report["samples"] if x["mode"] == mode),
            "min_ms": min(x["elapsed_ms"] for x in report["samples"] if x["mode"] == mode),
            "max_ms": max(x["elapsed_ms"] for x in report["samples"] if x["mode"] == mode),
            "samples": args.rounds,
        }
        for mode in ("incremental", "clean")
    }
    save()
    print(json.dumps(report["timings"], indent=2))


if __name__ == "__main__":
    main()
