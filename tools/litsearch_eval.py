#!/usr/bin/env python3
"""Run the public LitSearch labels against Citation Loom's metadata search API."""
import argparse
import collections
import datetime
import hashlib
import json
import math
import pathlib
import re
import select
import sqlite3
import subprocess
import urllib.error
import urllib.parse
import urllib.request

REVISION = "9573fb284a1026c998df47024b888a163f0f0e25"
BASE = f"https://huggingface.co/datasets/princeton-nlp/LitSearch/resolve/{REVISION}"
MODES = {
    "structured_hybrid": (False, "hybrid"),
    "natural_hybrid": (True, "hybrid"),
    "natural_bm25": (True, "bm25"),
    "natural_metadata": (True, "metadata"),
}
COUNTS = {"inline_acl": 98, "inline_nonacl": 253, "manual_acl": 155, "manual_iclr": 91}
K = 10
MAX_FILE = 8 * 1024 * 1024


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def json_text(obj):
    return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def records(path):
    if path.stat().st_size > MAX_FILE:
        raise RuntimeError("LitSearch projection exceeds 8 MiB")
    with path.open(encoding="utf-8") as file:
        for line in file:
            yield json.loads(line)


def write(path, obj):
    path.write_text(json.dumps(obj, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def parquet(index):
    return f"{BASE}/corpus_clean/full-{index:05}-of-00006.parquet"


def sql(value):
    return "'" + str(value).replace("'", "''") + "'"


def project(directory):
    directory = directory.resolve()
    directory.mkdir(parents=True, exist_ok=True)
    extensions = directory/"duckdb-extensions"
    temp = directory/"duckdb-tmp"
    extensions.mkdir(exist_ok=True)
    temp.mkdir(exist_ok=True)
    setup = [
        f"SET extension_directory={sql(extensions)}", f"SET temp_directory={sql(temp)}",
        "SET max_temp_directory_size='80MB'", "SET memory_limit='400MB'",
        "INSTALL httpfs", "LOAD httpfs",
    ]
    query_path = directory/"queries.parquet"
    if not query_path.exists():
        subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                        "--max-time", "30", "--max-filesize", "1048576",
                        f"{BASE}/query/full-00000-of-00001.parquet", "-o", str(query_path)], check=True)
    queries = directory/"queries.jsonl"
    if not queries.exists():
        setup.append(f"COPY (SELECT * FROM read_parquet({sql(query_path)})) TO {sql(queries)} (FORMAT JSON)")
    for index in range(6):
        path = directory/f"metadata-{index:02}.jsonl"
        if not path.exists():
            setup.append(
                f"COPY (SELECT corpusid,title,citations FROM read_parquet({sql(parquet(index))})) "
                f"TO {sql(path)} (FORMAT JSON)"
            )
    subprocess.run(["duckdb",":memory:","-c",";\n".join(setup)], check=True, timeout=300)
    files = {}
    for index in range(6):
        file = directory/f"metadata-{index:02}.jsonl"
        count = sum(1 for _ in records(file))
        files[file.name] = {"source":parquet(index),"sha256":digest(file.read_bytes()),"records":count}
    exact = sum(item["records"] for item in files.values())
    if exact != 64183:
        raise RuntimeError(f"expected 64,183 source rows, received {exact}")
    manifest = {
        "revision":REVISION,"license":"ODC-BY-1.0","projection":["corpusid","title","citations"],
        "corpus":files,"queries_sha256":digest(queries.read_bytes()),"queries_parquet_sha256":digest(query_path.read_bytes()),
        "queries_source":f"{BASE}/query/full-00000-of-00001.parquet",
        "observed":datetime.datetime.fromtimestamp(queries.stat().st_mtime, datetime.timezone.utc).date().isoformat(),
    }
    write(directory/"projection.json",manifest)


def pinned(directory):
    manifest=json.loads((directory/"projection.json").read_bytes())
    if manifest["revision"] != REVISION or manifest["license"] != "ODC-BY-1.0":
        raise RuntimeError("unexpected LitSearch release or database terms")
    if digest((directory/"queries.jsonl").read_bytes()) != manifest["queries_sha256"]:
        raise RuntimeError("the frozen evaluation queries changed")
    return manifest


def identity_and_title(data):
    number = data["corpusid"]
    title = data["title"].strip() if isinstance(data["title"],str) else ""
    if not isinstance(number,int) or number <= 0 or not title or len(title.encode()) > 4096:
        return None
    return f"s2:{number}", title


def normalized(data, source, observed):
    identity = identity_and_title(data)
    if identity is None:
        return None
    key, title = identity
    targets = data["citations"]
    if targets is not None:
        targets = sorted({f"s2:{item}" for item in targets if isinstance(item,int) and item > 0})[:4096]
    return {
        "schema":1,"key":key,"action":"upsert",
        "receipt":{"provider":"litsearch","source":source["source"],"raw_sha256":source["sha256"],
                   "date_basis":"observed","effective_at":observed,"observed_at":observed},
        "record":{"title":title,"kind":"article","authors":[],"venue":None,"venue_id":None,"subject":"computing",
                  "published":None,"published_year":None,"access":None,"text":None,"references":targets},
    }


def ingest(directory, binary, db):
    manifest = pinned(directory)
    if db.exists():
        raise RuntimeError("choose a new ledger for this external evaluation")
    totals = collections.Counter()
    pending = []
    def flush():
        if not pending:
            return
        run = subprocess.run([str(binary.resolve()),"--db",str(db),"ingest","-"],
                             input=json_text(pending).encode(),capture_output=True,check=True,timeout=60)
        report=json.loads(run.stdout)
        totals["inserted"]+=report["inserted"]
        pending.clear()
    for name, source in manifest["corpus"].items():
        path=directory/name
        if digest(path.read_bytes())!=source["sha256"]:
            raise RuntimeError(f"projection changed: {name}")
        for data in records(path):
            event=normalized(data,source,manifest["observed"])
            totals["read"]+=1
            if event is None:
                totals["skipped"]+=1
                continue
            pending.append(event)
            if len(pending)==500:
                flush()
    flush()
    print(json.dumps(totals,indent=2))


def coverage(directory, manifest, queries):
    identities = set()
    scanned = 0
    absent = collections.Counter()
    for name, receipt in manifest["corpus"].items():
        path = directory/name
        if digest(path.read_bytes()) != receipt["sha256"]:
            raise RuntimeError(f"projection changed: {name}")
        for data in records(path):
            scanned += 1
            valid = identity_and_title(data)
            if valid is not None:
                identities.add(valid[0])
    for row in queries:
        absent[row["query_set"]] += sum(f"s2:{n}" not in identities for n in row["corpusids"])
    return identities, {"projection_rows":scanned,"indexed_works":len(identities),
                        "excluded_rows":scanned-len(identities),"missing_target_occurrences":sum(absent.values()),
                        "missing_targets_by_cohort":dict(absent)}


def api(base, path, **params):
    try:
        with urllib.request.urlopen(base+path+"?"+urllib.parse.urlencode(params),timeout=90) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        if error.code!=400:
            raise
        value=json.load(error)
        return {"reject":value.get("message",str(error))}


def metrics(gold, hits):
    gained = [key in gold for key in hits]
    return {
        "recall_at_10":sum(gained)/len(gold),
        "ndcg_at_10":sum(p/math.log2(i+2) for i,p in enumerate(gained))
            /sum(1/math.log2(i+2) for i in range(min(K,len(gold)))),
        "mrr_at_10":next((1/(i+1) for i,p in enumerate(gained) if p),0.0),
    }


def measure(result):
    groups=collections.defaultdict(list)
    for case in result:
        names=("all",case["cohort"],"author_written" if case["cohort"].startswith("manual") else "inline_reviewed")
        for name in names:
            for mode,outcome in case["modes"].items():
                grades=metrics(case["gold"],outcome["results"])
                grades["rejected"]=int(outcome.get("reject") is not None)
                groups[(name,mode)].append(grades)
    summaries={}
    for (name,mode), cases in sorted(groups.items()):
        summaries.setdefault(name,{})[mode]={"questions":len(cases),**{
            metric:sum(c[metric] for c in cases)/len(cases) for metric in cases[0] if metric!="rejected"},
            "rejected":sum(c["rejected"] for c in cases)}
    return summaries


def run(directory,binary,db,output,source):
    manifest=pinned(directory)
    queries=list(records(directory/"queries.jsonl"))
    if collections.Counter(q["query_set"] for q in queries) != COUNTS:
        raise RuntimeError("LitSearch question cohorts changed")
    ids, accounting = coverage(directory, manifest, queries)
    with sqlite3.connect(db.resolve().as_uri()+"?mode=ro", uri=True) as sql:
        archived = {key for (key,) in sql.execute("SELECT DISTINCT key FROM events")}
    if archived != ids:
        raise RuntimeError("the evaluation ledger does not match the identified metadata projection")
    child=subprocess.Popen([str(binary.resolve()),"--db",str(db),"serve","--bind","127.0.0.1:0"],
                           stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
    try:
        if not select.select([child.stdout],[],[],15)[0]:
            raise RuntimeError("the local evaluation server did not start")
        address=re.search(r"http://127\.0\.0\.1:\d+",child.stdout.readline()).group(0)
        collection=api(address,"/api/stats")
        if collection["with_abstract"] or collection["with_full_text"] or collection["records"]!=len(ids):
            raise RuntimeError("wrong metadata evaluation corpus")
        cases=[]
        for index, query in enumerate(queries):
            gold=sorted({f"s2:{number}" for number in query["corpusids"]})
            normalized=" ".join(re.findall(r"[^\W_]+",query["query"].lower()))
            row={"number":index,"cohort":query["query_set"],"query_sha256":digest(query["query"].encode()),
                 "gold":gold,"modes":{}}
            cases.append(row)
            for name,(natural,rank) in MODES.items():
                args={"q":query["query"] if natural else normalized,"rank":rank,"limit":K}
                if natural:
                    args["natural"]="true"
                result=api(address,"/api/search",**args)
                row["modes"][name]={"results":[hit["id"] for hit in result.get("hits",[])],
                                    "total":result.get("total",0),"reject":result.get("reject")}
            if (index+1)%100==0:
                print(f"evaluated {index+1} questions",flush=True)
        result={"schema":1,"source":source,"binary_sha256":digest(binary.read_bytes()),
                "projection":manifest,"collection":collection,"coverage":accounting,"questions":cases,"metrics":measure(cases)}
        write(output,result)
    finally:
        child.terminate()
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def verify(directory, output):
    report=json.loads(output.read_bytes())
    manifest=pinned(directory)
    if report["projection"]!=manifest:
        raise RuntimeError("evaluation input differs")
    queries=list(records(directory/"queries.jsonl"))
    if collections.Counter(q["query_set"] for q in queries) != COUNTS:
        raise RuntimeError("incorrect LitSearch cohorts")
    keys, accounting = coverage(directory, manifest, queries)
    if report["coverage"] != accounting or report["collection"]["records"] != len(keys):
        raise RuntimeError("index coverage differs from the projection")
    for index,(query,result) in enumerate(zip(queries,report["questions"],strict=True)):
        if (result["number"],result["cohort"],result["query_sha256"],result["gold"])!=(
            index,query["query_set"],digest(query["query"].encode()),sorted({f"s2:{n}" for n in query["corpusids"]})):
            raise RuntimeError(f"wrong question identity or ground truth at {index}")
        if set(result["modes"])!=set(MODES):
            raise RuntimeError("missing retrieval mode")
        for outcome in result["modes"].values():
            hits=outcome["results"]
            if len(hits)!=min(K,outcome["total"]) or len(hits)!=len(set(hits)):
                raise RuntimeError("invalid ranked result count")
            if not set(hits).issubset(keys):
                raise RuntimeError("unexpected work ID in results")
    if measure(report["questions"])!=report["metrics"]:
        raise RuntimeError("reported metrics disagree with ranked answers")
    print(json.dumps(report["metrics"],indent=2))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    commands=parser.add_subparsers(dest="command",required=True)
    for name in ("project","ingest","run","verify"):
        command=commands.add_parser(name)
        command.add_argument("directory",type=pathlib.Path)
        if name in ("ingest","run"):
            command.add_argument("binary",type=pathlib.Path)
            command.add_argument("db",type=pathlib.Path)
        if name in ("run","verify"):
            command.add_argument("output",type=pathlib.Path)
        if name=="run":
            command.add_argument("--source",required=True)
    args=parser.parse_args()
    if args.command=="project":
        project(args.directory)
    elif args.command=="ingest":
        ingest(args.directory,args.binary,args.db)
    elif args.command=="run":
        if not re.fullmatch(r"[0-9a-f]{40}",args.source):
            parser.error("the source must be a full commit SHA")
        run(args.directory,args.binary,args.db,args.output,args.source)
    else:
        verify(args.directory,args.output)


if __name__=="__main__":
    main()
