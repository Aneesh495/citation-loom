#!/usr/bin/env python3
"""Bind a larger-corpus trial to provider captures and measured query outcomes."""
import argparse
import collections
import hashlib
import json
import math
import os
import stat
import pathlib
import platform
import re
import subprocess

MAX_PAGE_BYTES = 16 * 1024 * 1024


def sha(raw):
    return hashlib.sha256(raw).hexdigest()


def read(path):
    return json.loads(path.read_bytes())


def percentile(values, fraction):
    values=sorted(values)
    return values[max(0,math.ceil(len(values)*fraction)-1)]


def bounded_capture(path):
    if path.is_symlink():
        raise RuntimeError(f"symlinked capture {path}")
    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(path, flags)
    try:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode):
            raise RuntimeError(f"capture must be a regular file {path}")
        if info.st_size > MAX_PAGE_BYTES:
            raise RuntimeError(f"oversized capture {path}")
        with os.fdopen(fd, "rb", closefd=False) as stream:
            raw = stream.read(MAX_PAGE_BYTES + 1)
        if len(raw) > MAX_PAGE_BYTES:
            raise RuntimeError(f"oversized capture {path}")
        return raw
    finally:
        os.close(fd)


def inventory(directory):
    files={}
    unique=set()
    by_subject={}
    for field in sorted(directory.iterdir()):
        if field.is_symlink():
            raise RuntimeError(f"symlinked capture field {field}")
        if not field.is_dir():
            continue
        keys=set()
        rows=0
        for path in sorted(field.glob("*.json")):
            raw=bounded_capture(path)
            data=json.loads(raw)
            if data["source"]!="https://api.crossref.org/works":
                raise RuntimeError(f"unexpected capture source {path}")
            items=data["message"]["items"]
            candidates={item["DOI"].strip().lower() for item in items if item.get("title") and item.get("DOI")}
            keys.update(candidates)
            rows+=len(items)
            files[str(path.relative_to(directory))]={
                "sha256":sha(raw),"receipt":data["raw_sha256"],"rows":len(items),"request":data["request"],
            }
        if rows:
            by_subject[field.name]={"raw_rows":rows,"unique_titled_dois":len(keys)}
            unique.update(keys)
    return files,by_subject,len(unique)


def verify_workload(samples, query_file, num_repeats):
    queries=query_file.read_text().splitlines()
    ranks=("hybrid","bm25","metadata")
    expected={(i,rank,query) for i in range(num_repeats) for rank in ranks for query in queries}
    actual={(s["round"],s["rank"],s["query"]) for s in samples}
    if actual!=expected or len(samples)!=len(expected):
        raise RuntimeError("benchmark scope did not match the query matrix")
    matches={}
    for sample in samples:
        key=(sample["rank"],sample["query"])
        value=(sample["total"],sample["top_ids_sha256"])
        if matches.setdefault(key,value)!=value or not math.isfinite(sample["elapsed_ms"]) or sample["elapsed_ms"]<=0:
            raise RuntimeError("unstable result or invalid timing")
    return {r:{
        f"p{int(p*100)}_ms":percentile([s["elapsed_ms"] for s in samples if s["rank"]==r],p)
        for p in (0.5,0.95,0.99)
    } for r in ranks}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures",type=pathlib.Path)
    parser.add_argument("ingest",type=pathlib.Path)
    parser.add_argument("resume",type=pathlib.Path)
    parser.add_argument("replay",type=pathlib.Path)
    parser.add_argument("bench",type=pathlib.Path)
    parser.add_argument("queries",type=pathlib.Path)
    parser.add_argument("db",type=pathlib.Path)
    parser.add_argument("output",type=pathlib.Path)
    parser.add_argument("--source",required=True)
    args=parser.parse_args()
    if not re.fullmatch("[a-f0-9]{40}",args.source):
        parser.error("provide the exact source commit")
    files,subjects,unique=inventory(args.captures)
    bench=read(args.bench)
    latencies=verify_workload(bench["samples"],args.queries,15)
    ingest,resume,replay=map(read,(args.ingest,args.resume,args.replay))
    raw_rows=sum(v["raw_rows"] for v in subjects.values())
    inputs=sum(v["input_records"] for run in (ingest,resume) for v in run["fields"])
    skipped=sum(v["skipped"] for run in (ingest,resume) for v in run["fields"])
    stats=bench["stats"]
    if inputs!=raw_rows or not unique-skipped<=stats["records"]<=unique:
        raise RuntimeError("indexed record count disagrees with the capture inventory")
    if bench["stats"]["head"]!=resume["head"] or replay["head"]!=resume["head"] or any(
        r["inserted"] or r["pages"] for r in replay["fields"]
    ):
        raise RuntimeError("resume or replay advanced the wrong generation")
    if stats["works"]!=sum(stats["by_subject"].values()) or stats["records"]!=stats["by_source"]["crossref"]:
        raise RuntimeError("work or source counters disagree")
    data={"schema":1,"source":args.source,"os":platform.platform(),"cpu":platform.machine(),
          "rustc":subprocess.check_output(["rustc","--version"],text=True).strip(),
          "sqlite_database_bytes":args.db.stat().st_size,"capture_manifest":files,"capture_by_subject":subjects,
          "raw_rows":raw_rows,"unique_titled_dois":unique,"adapter_skips":skipped,"ingest":ingest,"resume":resume,
          "replay":replay,"warm_latency":latencies,"benchmark":bench,"queries_sha256":sha(args.queries.read_bytes())}
    args.output.write_text(json.dumps(data,ensure_ascii=False,indent=2)+"\n")
    print(json.dumps({"source":args.source,"stats":stats,"warm_latency":latencies,
                      "capture_pages":len(files),"sqlite_database_bytes":data["sqlite_database_bytes"]},indent=2))


if __name__=="__main__":
    main()
