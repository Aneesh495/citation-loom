#!/usr/bin/env python3
"""Compare process startup and exact search output on equivalent ledgers."""
import argparse
import hashlib
import json
import pathlib
import platform
import re
import shutil
import statistics
import subprocess
import time

QUERIES = (
    "quantum hall",
    'venue:"Physical Review Letters" year:1980..1985',
    "sparse regularization subject:mathematics",
    "nonexistenttoken",
)


def invoke(binary, db, *args):
    start = time.monotonic_ns()
    result = subprocess.run(
        [str(binary), "--db", str(db), *args], capture_output=True, timeout=90, check=False,
    )
    millis = (time.monotonic_ns() - start) / 1_000_000
    return result, millis


def row(binary, db, *args):
    result, millis = invoke(binary, db, *args)
    return {"exit": result.returncode, "elapsed_ms": millis, "stdout": result.stdout.decode(),
            "stderr": result.stderr.decode()}


def summary(samples):
    return {
        "median_ms": statistics.median(samples),
        "min_ms": min(samples),
        "max_ms": max(samples),
        "samples": len(samples),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=pathlib.Path)
    parser.add_argument("candidate", type=pathlib.Path)
    parser.add_argument("ledger", type=pathlib.Path)
    parser.add_argument("scratch", type=pathlib.Path)
    parser.add_argument("--baseline-source", required=True)
    parser.add_argument("--source", required=True)
    parser.add_argument("--rounds", type=int, default=3, choices=range(1, 7))
    args = parser.parse_args()
    if not all(re.fullmatch("[0-9a-f]{40}", source) for source in (args.baseline_source, args.source)):
        parser.error("both source revisions must be full Git SHAs")
    for suffix in ("-wal", "-shm"):
        if pathlib.Path(str(args.ledger) + suffix).exists():
            parser.error("close all connections to the baseline ledger before copying")
    if args.ledger.stat().st_size > 512 * 1024 * 1024:
        parser.error("the baseline exceeds the bounded 512 MiB ledger")
    args.scratch.mkdir(parents=True, exist_ok=True)
    candidate_db = args.scratch / "candidate.db"
    if candidate_db.exists():
        parser.error("use a new scratch directory for each independent run")
    shutil.copyfile(args.ledger, candidate_db)
    programs = {"baseline": args.baseline.resolve(), "prepared": args.candidate.resolve()}
    database = {"baseline": args.ledger, "prepared": candidate_db}
    report = {
        "schema": 1, "source": args.source, "baseline_source": args.baseline_source,
        "platform": platform.platform(),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "protocol": "new process per query, warmed filesystem, serial, alternating path order",
        "queries": QUERIES, "rounds": args.rounds,
        "baseline_db_bytes": args.ledger.stat().st_size,
        "binary_sha256": {key: hashlib.sha256(bin.read_bytes()).hexdigest() for key, bin in programs.items()},
        "preparation": row(programs["prepared"], candidate_db, "index", "prepare"),
        "warmup": [], "samples": [],
    }
    def save():
        (args.scratch / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    save()
    if report["preparation"]["exit"] != 0:
        raise RuntimeError("index preparation failed")
    status = row(programs["prepared"], candidate_db, "index", "status")
    report["reopened_status"] = status
    if status["exit"] != 0 or json.loads(status["stdout"]) != json.loads(report["preparation"]["stdout"]):
        save()
        raise RuntimeError("prepared index did not survive restart")

    expected = {}
    def measure(path, query, round_no, target):
        result, millis = invoke(programs[path], database[path], "search", query, "--limit", "20")
        sample = {"path": path, "query": query, "round": round_no, "elapsed_ms": millis,
                  "exit": result.returncode, "stderr": result.stderr.decode(),
                  "sha256": hashlib.sha256(result.stdout).hexdigest()}
        target.append(sample)
        if result.returncode != 0:
            save()
            raise RuntimeError("query failed")
        sample["hits"] = json.loads(result.stdout)["total"]
        if expected.setdefault(query, sample["sha256"]) != sample["sha256"]:
            save()
            raise RuntimeError("query output diverged")
    for query in QUERIES:
        for path in programs:
            measure(path, query, None, report["warmup"])
    for i in range(args.rounds):
        for j, query in enumerate(QUERIES):
            for path in (programs if (i+j) % 2 == 0 else reversed(programs)):
                measure(path, query, i, report["samples"])
    report["timings"] = {
        path: summary([x["elapsed_ms"] for x in report["samples"] if x["path"] == path]) for path in programs
    }
    report["prepared_db_bytes"] = candidate_db.stat().st_size
    save()
    print(json.dumps(report["timings"], indent=2))


if __name__ == "__main__":
    main()
