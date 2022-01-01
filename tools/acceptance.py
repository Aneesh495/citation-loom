#!/usr/bin/env python3
"""Capture CLI evidence and independently check outcome semantics."""
import argparse
import copy
import hashlib
import json
import math
import pathlib
import re
import sqlite3
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "fixtures"
SOURCE = re.compile(r"[0-9a-f]{40}")
SCHEMA = 3
ORIGINAL = "doi:10.1371/journal.pone.0217592"
CORRECTION = "doi:10.1371/journal.pone.0224120"
ARXIV = "arxiv:1706.03762"
CUTOFF = "2019-10-01"
HOUSTON = "doi:10.1371/journal.pone.0148890"
HOUSTON_NOTICE = "doi:10.1371/journal.pone.0151226"
HOUSTON_CUTOFF = "2016-03-01"
HOUSTON_QUERY = 'title:houston title:"heat exposure"'
RANKS = ("hybrid", "bm25", "metadata")
QUERIES = {
    "old-phrase": ('title:"urban heat" author:"Mira Silva" year:2020', "2021-06-01", {"toy:alpha"}),
    "old-cites": ("cites:toy:gamma", "2021-06-01", {"toy:alpha", "toy:beta"}),
    "new-cites": ("cites:toy:gamma", None, {"toy:beta"}),
    "reverse": ("citedby:toy:alpha", None, {"toy:beta"}),
    "Boolean": ("title:thermal OR title:canopy -kind:correction", None, {"toy:alpha", "toy:gamma"}),
    "retraction": ("retracted:true", None, {"toy:beta"}),
    "unknown-before": ("title:unknown", "2021-06-01", set()),
    "unknown-now": ("title:unknown", None, {"toy:unknown"}),
    "text-rights": ("text:cooled", None, {"toy:alpha"}),
}
PROVIDER_INPUTS = ("provider-demo.json", "provider-captures.json", "provider-capture-failures.json", "pmc-version-registry.json")
INPUTS = ("toy-initial.json", "toy-updates.json", "judgments.json", "benchmark.txt", *PROVIDER_INPUTS)


class InvalidEvidence(RuntimeError):
    pass


def require(condition, message):
    if not condition:
        raise InvalidEvidence(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def bytes_of(data):
    return json.dumps(data, indent=2, ensure_ascii=False, sort_keys=True).encode() + b"\n"


def read(name):
    return json.loads((FIXTURES / name).read_bytes())


def inputs():
    return {name: digest((FIXTURES / name).read_bytes()) for name in INPUTS}


def cli(binary, db, *args, failure=False, text=False):
    command = [str(binary.resolve()), "--db", str(db), *map(str,args)]
    proc = subprocess.run(command, capture_output=True, text=True, timeout=120)
    if failure:
        require(proc.returncode != 0, f"expected CLI rejection: {args}")
        return {"exit": proc.returncode, "stderr": proc.stderr}
    require(proc.returncode == 0, f"CLI failed: {args}: {proc.stderr}")
    return proc.stdout if text else json.loads(proc.stdout)


def search(binary, db, query, as_of=None, **kwargs):
    args = ["search", query, "--limit", str(kwargs.get("limit",100)), "--rank", kwargs.get("rank","hybrid")]
    if as_of:
        args += ["--as-of", as_of]
    return cli(binary,db,*args)


def ids(result):
    return [hit["id"] for hit in result["hits"]]


def rating_metrics(judgments, results):
    values = []
    for case, result in zip(judgments,results,strict=True):
        grades = case["grades"]
        ids_at_k = ids(result)[:10]
        numbers = [grades.get(key,0) for key in ids_at_k]
        ranked = sorted(grades.values(),reverse=True)[:10]
        dcg = lambda relevance: sum((2**grade-1)/math.log2(i+2) for i,grade in enumerate(relevance))
        observed = dcg(numbers)
        ideal = dcg(ranked)
        values.append({
            "id": case["id"],
            "ndcg_at_10": observed/ideal if ideal else 0,
            "recall_at_10": sum(n > 0 for n in numbers)/sum(n > 0 for n in grades.values()),
            "reciprocal_rank": next((1/(i+1) for i,n in enumerate(numbers) if n>0),0),
        })
    return {key: sum(v[key] for v in values)/len(values) for key in values[0] if key!="id"}


def refresh_run(binary, folder):
    db = pathlib.Path(folder) / "refresh.db"
    cli(binary,db,"ingest",FIXTURES / "toy-initial.json")
    pre = cli(binary,db,"index","prepare")
    edits = [e for e in read("toy-updates.json") if e["key"] in ("toy:alpha", "toy:other")]
    inserted = copy.deepcopy(edits[0])
    inserted["key"] = "toy:aardvark"
    inserted["record"]["title"] = "Quantum tide predictor"
    inserted["record"]["references"] = ["toy:beta"]
    edits.append(inserted)
    path = pathlib.Path(folder) / "refresh.json"
    path.write_bytes(bytes_of(edits))
    batch = cli(binary,db,"ingest",path)
    updated = cli(binary,db,"index","prepare")
    reopened = cli(binary,db,"index","status")
    queries = ("title:quantum", "title:archival", "archivl", "cites:toy:beta", "year:2022 subject:climate")
    incremental = [search(binary,db,q) for q in queries]
    incremental_size = cli(binary,db,"stats")
    fresh = cli(binary,db,"index","clear")
    rebuilt = cli(binary,db,"index","prepare")
    clean = [search(binary,db,q) for q in queries]
    clean_size = cli(binary,db,"stats")
    return {"base":pre,"batch":batch,"updated":updated,"reopened":reopened,"cleared":fresh,
            "clean":rebuilt,"queries":queries,"incremental_results":incremental,"clean_results":clean,
            "incremental_sizes":incremental_size,"clean_sizes":clean_size}


def run(binary, source):
    require(SOURCE.fullmatch(source), "expected exact Git source SHA")
    with tempfile.TemporaryDirectory(prefix="citation-loom-acceptance-") as folder:
        toy, provider, reverse = [pathlib.Path(folder) / f"{name}.db" for name in ("toy","provider","reverse")]
        load = cli(binary,toy,"demo","--corpus","toy")
        replay = cli(binary,toy,"demo","--corpus","toy")
        golden = {name: search(binary,toy,q,date) for name,(q,date,_) in QUERIES.items()}
        temporal = {
            "before": cli(binary,toy,"trail","toy:alpha","--as-of","2021-06-01"),
            "after": cli(binary,toy,"trail","toy:alpha"),
        }
        incompatible = cli(binary,toy,"review","toy:alpha","toy:correction","merge",
                           "--observed","2024-01-01","--reason","negative control",failure=True)
        split = cli(binary,toy,"review","toy:alpha","toy:repost","split",
                    "--observed","2024-01-01","--reason","test forced separation")
        split_current = cli(binary,toy,"show","toy:repost")
        split_old = cli(binary,toy,"show","toy:repost","--as-of","2021-06-01")
        rollback = cli(binary,toy,"checkout",1)
        rolled = cli(binary,toy,"show","toy:alpha")
        refused_write = cli(binary,toy,"demo","--corpus","toy",failure=True)
        resume = cli(binary,toy,"checkout")
        for key in ("toy:alpha","toy:repost"):
            cli(binary,toy,"revoke",key,"--reason","fixture rights withdrawal")
        revoked = {
            "old_lookup":cli(binary,toy,"show","toy:alpha","--generation",1,failure=True),
            "export":cli(binary,toy,"export","toy:beta","--generation",1,"--format","json"),
            "replay":cli(binary,toy,"demo","--corpus","toy"),
            "head":cli(binary,toy,"stats")["head"],
        }
        for filename in ("toy-updates.json","toy-initial.json"):
            cli(binary,reverse,"ingest",FIXTURES / filename)
        late = cli(binary,reverse,"show","toy:alpha")
        cli(binary,provider,"demo")
        official = {
            "stats": cli(binary,provider,"stats"),
            "old_original":cli(binary,provider,"show",ORIGINAL,"--as-of",CUTOFF),
            "new_original":cli(binary,provider,"show",ORIGINAL),
            "old_correction":cli(binary,provider,"show",CORRECTION,"--as-of",CUTOFF,failure=True),
            "new_correction":cli(binary,provider,"show",CORRECTION),
            "old_trail":cli(binary,provider,"trail",ORIGINAL,"--as-of",CUTOFF),
            "new_trail":cli(binary,provider,"trail",ORIGINAL),
            "old_query":search(binary,provider,'title:"city analogues"',CUTOFF),
            "new_query":search(binary,provider,'title:"city analogues"'),
            "houston_before": search(binary,provider,HOUSTON_QUERY,HOUSTON_CUTOFF),
            "houston_after": search(binary,provider,HOUSTON_QUERY),
            "houston_old_trail": cli(binary,provider,"trail",HOUSTON,"--as-of",HOUSTON_CUTOFF),
            "houston_new_trail": cli(binary,provider,"trail",HOUSTON),
            "houston_original": cli(binary,provider,"show",HOUSTON),
            "houston_notice": cli(binary,provider,"show",HOUSTON_NOTICE),
            "arxiv_old":cli(binary,provider,"show",ARXIV,"--as-of","2018-01-01"),
            "arxiv_new":cli(binary,provider,"show",ARXIV),
            "distinct_dois":cli(binary,provider,"review",ORIGINAL,CORRECTION,"merge",
                               "--observed","2026-12-23","--reason","incompatible work test",failure=True),
        }
        judgments = read("judgments.json")
        ranking = {rank: [search(binary,provider,item["query"],limit=10,rank=rank) for item in judgments] for rank in RANKS}
        sensitivity = {
            "year": search(binary,provider,'title:"city analogues" year:2019'),
            "subject": search(binary,provider,'title:"city analogues" subject:computing'),
            "pmc_filter": search(binary,provider,'title:"city analogues" source:pmc'),
            "venue": search(binary,provider,'title:"city analogues" venue:"PLOS ONE"'),
            "year_excluded": search(binary,provider,'title:"city analogues" year:2018'),
        }
        bench = cli(binary,provider,"bench",FIXTURES/"benchmark.txt","--repeats",15)
        prepared = {
            "written": cli(binary,provider,"index","prepare"),
            "reopened": cli(binary,provider,"index","status"),
            "query": search(binary,provider,HOUSTON_QUERY),
            "other_date": cli(binary,provider,"index","status","--as-of",HOUSTON_CUTOFF),
        }
        # Corrupt the derived index and recompute its ordinary digest. Search must use the ledger.
        junk = b"an intentionally invalid zstd frame"
        with sqlite3.connect(provider) as conn:
            conn.execute("UPDATE prepared_index SET payload=?,digest=?", (junk,digest(junk)))
        prepared["corrupt_status"] = cli(binary,provider,"index","status")
        prepared["fallback_query"] = search(binary,provider,HOUSTON_QUERY)
        cli(binary,provider,"index","prepare")
        prepared["revoked"] = cli(binary,provider,"revoke","pmc:PMC4749320","--reason","archive rights fixture")
        prepared["revoked_status"] = cli(binary,provider,"index","status","--generation",1)
        prepared["revoked_text_query"] = search(binary,provider,'title:houston text:"heat index"')
        sensitivity["review"] = cli(binary,provider,"review","pmc:PMC6619606","openalex:W2960633364","split",
                                    "--observed","2026-12-23","--reason","measure duplicate sensitivity")
        sensitivity["split_query"] = search(binary,provider,'title:"city analogues"')
        refresh = refresh_run(binary, folder)
    return {
        "schema":SCHEMA,"source":source,"inputs":inputs(),"load":load,"replay":replay,
        "golden":golden,"temporal":temporal,"split":split,"split_current":split_current,
        "split_old":split_old,"rollback":rollback,"rolled":rolled,"refused_write":refused_write,
        "resume":resume,"revoked":revoked,"incompatible":incompatible,"late":late,
        "provider":official,"ranking":ranking,"metrics":{r:rating_metrics(judgments,ranking[r]) for r in RANKS},
        "sensitivity":sensitivity,"benchmark":bench,"prepared":prepared,"refresh":refresh,
    }


def verify_search(result, expected=None):
    hit_ids = ids(result)
    require(len(hit_ids)==len(set(hit_ids)), "duplicate work in search response")
    require(result["total"] >= result["offset"] + len(hit_ids), "search count does not cover page")
    if expected is not None:
        require(set(hit_ids)==expected and result["total"]==len(expected), "golden query mismatch")
    for hit in result["hits"]:
        parts = (hit["lexical_score"],hit["citation_bonus"],hit["recency_bonus"],hit["retraction_penalty"])
        require(all(math.isfinite(v) and v>=0 for v in parts), "invalid ranking component")
        require(math.isclose(hit["score"],sum(parts[:3])-parts[3],abs_tol=1e-10), "score components do not add up")
        for span in hit["evidence"]:
            data = span["excerpt"].encode()
            start,end = span["start"],span["end"]
            require(0 <= start < end <= len(data), "invalid evidence span")
            require(data[start:end].decode().isalnum(), "span does not delimit a token")


def key_members(work):
    return {member["key"]:member for member in work["members"]}


def graph(edges):
    return {(e["from"],e["to"],e["kind"]) for e in edges}


def independently_active(events, date):
    # This oracle never invokes SQLite, the Rust index, or the ranking code.
    active = {}
    for event in sorted(events,key=lambda e: (e["receipt"]["effective_at"] or e["receipt"]["observed_at"],e["receipt"]["observed_at"])):
        effective = event["receipt"]["effective_at"]
        if date and (not effective or effective > date):
            continue
        if event["action"] == "delete":
            active.pop(event["key"],None)
        else:
            active[event["key"]] = event["record"]
    return active


def verify(payload, source):
    require(payload["schema"]==SCHEMA and payload["source"]==source and SOURCE.fullmatch(source), "source or schema mismatched")
    require(payload["inputs"]==inputs(), "fixture digests mismatched")
    initial,updates = read("toy-initial.json"),read("toy-updates.json")
    require(payload["load"]["inserted"]==len(initial)+len(updates) and payload["replay"]["inserted"]==0, "idempotent replay failed")
    for name,(_,date,expected) in QUERIES.items():
        item = payload["golden"][name]
        require(item["head"]["generation"]==2 and item["as_of"]==date, "query snapshot missing")
        verify_search(item,expected)
    for label,date in (("before","2021-06-01"),("after",None)):
        records = independently_active(initial+updates,date)
        own = {("toy:alpha",target,"cites") for target in (records["toy:alpha"]["references"] or [])}
        edges = graph(payload["temporal"][label])
        actual = {edge for edge in edges if edge[0]=="toy:alpha" and edge[2]=="cites"}
        require(own==actual,"dated citation edges disagree with ledger reference state")
    require(("toy:correction","toy:alpha","corrects") in graph(payload["temporal"]["after"]), "correction edge missing")
    require("incompatible work kinds" in payload["incompatible"]["stderr"],"incompatible merge accepted")
    require(payload["split"]["generation"]==3 and payload["split_current"]["id"]=="toy:repost" and payload["split_old"]["id"]=="toy:alpha", "split changed historical membership")
    require(payload["rollback"]["generation"]==1 and payload["resume"]["generation"]==3, "rollback head mismatch")
    require(payload["rolled"]["members"][0]["record"]["title"]==initial[0]["record"]["title"], "rollback revision mismatch")
    require(payload["late"]["members"][0]["record"]["title"]==updates[0]["record"]["title"], "late capture replaced newer revision")
    require("restore latest" in payload["refused_write"]["stderr"], "old head accepted write")
    revoked = payload["revoked"]
    require(revoked["head"]["revocation_epoch"]==2 and revoked["replay"]["inserted"]==0 and "not found" in revoked["old_lookup"]["stderr"],"revoked source got through replay or rollback")
    export = revoked["export"]["paper_set"]
    require(export["head"]["revocation_epoch"]==2 and list(export["works"])==["toy:beta"],"export membership or rights epoch changed")
    require(all("Urban heat and tree canopy" not in m["record"]["title"] for k in export["works"] for m in export["works"][k]), "revoked title in clean export")

    official = payload["provider"]
    providers = read("provider-demo.json")
    provider_members = {e["key"]:e for e in providers}
    files = {r["sha256"]:r for r in read("provider-captures.json")}
    require(official["stats"]["records"]==len(provider_members), "provider record count mismatch")
    require(official["stats"]["with_abstract"]==2, "provider text counter mismatch")
    for label in ("old_original","new_original","new_correction","arxiv_old","arxiv_new","houston_original","houston_notice"):
        for key,member in key_members(official[label]).items():
            record = provider_members[key]
            r = member["receipt"]
            require(r==record["receipt"] and r["raw_sha256"] in files, "receipt differs from pinned disclosure")
            require(member["record"]==record["record"], "event metadata differs from pinned input")
    require(set(key_members(official["old_original"]))=={"pmc:PMC6619606"}, "current assertions leaked into historical view")
    require(set(key_members(official["new_original"]))=={"pmc:PMC6619606","openalex:W2960633364",ORIGINAL},"original aliases failed to resolve")
    require(set(key_members(official["new_correction"]))=={"pmc:PMC6795430","openalex:W2980635925"},"correction membership differs from provider records")
    require(official["new_original"]["id"]==ORIGINAL and official["new_correction"]["id"]==CORRECTION, "correction collapsed into the original")
    require("not found" in official["old_correction"]["stderr"] and "conflict" in official["distinct_dois"]["stderr"],"time or identity check failed")
    require((CORRECTION,ORIGINAL,"corrects") not in graph(official["old_trail"]) and
            (CORRECTION,ORIGINAL,"corrects") in graph(official["new_trail"]), "published correction did not change graph")
    require((CORRECTION,ORIGINAL,"cites") in graph(official["new_trail"]), "OpenAlex correction citation disappeared")
    require(any(edge["from"]==ORIGINAL and edge["kind"]=="cites" for edge in official["old_trail"]), "dated original citation evidence absent")
    verify_search(official["old_query"],{ORIGINAL})
    verify_search(official["new_query"],{ORIGINAL,CORRECTION})
    require(set(key_members(official["arxiv_old"]))=={ARXIV+"v1"} and
            set(key_members(official["arxiv_new"]))=={ARXIV+"v1",ARXIV+"v7"}, "arXiv version boundary failed")
    verify_search(official["houston_before"],{HOUSTON})
    verify_search(official["houston_after"],{HOUSTON,HOUSTON_NOTICE})
    dated_edge = (HOUSTON_NOTICE,HOUSTON,"corrects")
    require(dated_edge not in graph(official["houston_old_trail"]) and
            dated_edge in graph(official["houston_new_trail"]), "Houston correction did not change the dated graph")
    require((HOUSTON_NOTICE,HOUSTON,"cites") in graph(official["houston_new_trail"]), "Houston correction citation missing")
    require({"pmc:PMC4749320",HOUSTON}==set(key_members(official["houston_original"])) and
            {"pmc:PMC4798785"}==set(key_members(official["houston_notice"])), "Houston source identities changed")
    registry = {r["pmcid"]:r["versions"] for r in read("pmc-version-registry.json")["records"]}
    require(all(len(versions)==1 and versions[0]["pmcid"]==pmcid+".1" and versions[0]["current"]
                for pmcid,versions in registry.items()) and len(registry)==4, "registered PMC version counts changed")
    prepared = payload["prepared"]
    record = prepared["written"]
    require(record==prepared["reopened"] and record["bytes"]>0
            and re.fullmatch("[a-f0-9]{64}",record["sha256"]), "prepared snapshot did not survive restart")
    require(prepared["query"]==official["houston_after"] and prepared["fallback_query"]==official["houston_after"],
            "prepared or recovered index changed search outcome")
    require(prepared["other_date"] is None and prepared["corrupt_status"] is None
            and prepared["revoked_status"] is None, "prepared index crossed scope, corruption or rights boundary")
    require(prepared["revoked"]["revocation_epoch"]==1, "revocation did not advance rights")
    verify_search(prepared["revoked_text_query"],set())
    refresh = payload["refresh"]
    require(refresh["base"]["refresh"]=={"base_generation":None,"reused_works":0,"tokenized_works":5},
            "unexpected initial index record scope")
    require(refresh["batch"]["inserted"]==3 and refresh["updated"]==refresh["reopened"],
            "changed prepared index did not survive restart")
    require(refresh["updated"]["refresh"]=={"base_generation":1,"reused_works":3,"tokenized_works":2},
            "incremental work counts do not match the changed fixture")
    require(refresh["cleared"]["cleared"] and refresh["clean"]["refresh"]["reused_works"]==0,
            "control did not force a clean rebuild")
    require(refresh["incremental_results"]==refresh["clean_results"] and refresh["incremental_sizes"]==refresh["clean_sizes"],
            "prepared refresh differs from clean index")
    verify_search(refresh["incremental_results"][0],{"toy:aardvark"})
    verify_search(refresh["incremental_results"][1],set())
    require("archival" not in refresh["incremental_results"][2]["suggestions"].get("archivl",[]),
            "deleted term remained in the prepared vocabulary")
    judgments = read("judgments.json")
    for rank in RANKS:
        for result in payload["ranking"][rank]:
            verify_search(result)
            require(result["rank"]==rank and result["as_of"] is None, "incorrect ranking run scope")
        observed = rating_metrics(judgments,payload["ranking"][rank])
        require(payload["metrics"][rank]==observed, "reported metrics differ from ranked judgments")
    verify_search(payload["sensitivity"]["year"],{ORIGINAL,CORRECTION})
    verify_search(payload["sensitivity"]["subject"],set())
    verify_search(payload["sensitivity"]["pmc_filter"],{ORIGINAL,CORRECTION})
    verify_search(payload["sensitivity"]["venue"],{ORIGINAL,CORRECTION})
    verify_search(payload["sensitivity"]["year_excluded"],set())
    verify_search(payload["sensitivity"]["split_query"],{ORIGINAL,CORRECTION,"pmc:PMC6619606"})
    benchmark = payload["benchmark"]
    queries = (FIXTURES/"benchmark.txt").read_text().splitlines()
    expected = {(i,rank,q) for i in range(15) for rank in RANKS for q in queries}
    samples = benchmark["samples"]
    require(len(samples)==len(expected) and {(s["round"],s["rank"],s["query"]) for s in samples}==expected, "benchmark samples missing or repeated")
    repeated = {}
    for sample in samples:
        require(math.isfinite(sample["elapsed_ms"]) and sample["elapsed_ms"] > 0, "invalid timing")
        key = (sample["rank"],sample["query"])
        outcome = (sample["top_ids_sha256"],sample["total"])
        require(repeated.setdefault(key,outcome)==outcome, "ranked results drifted across repeats")


def write(directory, payload):
    raw = bytes_of(payload)
    (directory/"acceptance.json").write_bytes(raw)
    (directory/"acceptance.sha256").write_text(digest(raw)+"  acceptance.json\n")


def verify_bundle(directory, source):
    raw = (directory/"acceptance.json").read_bytes()
    require((directory/"acceptance.sha256").read_text()==digest(raw)+"  acceptance.json\n", "evidence file checksum mismatch")
    data = json.loads(raw)
    verify(data,source)
    return data


def controls(payload, source):
    def late_citation(data):
        data["temporal"]["after"].append(next(e for e in data["temporal"]["before"] if e["from"]=="toy:alpha" and e["to"]=="toy:gamma"))
    def collapse(data):
        data["provider"]["new_correction"]["id"]=ORIGINAL
    def early_source(data):
        data["provider"]["old_original"]["members"].append(data["provider"]["new_original"]["members"][0])
    def stale_rights(data):
        data["revoked"]["export"]["paper_set"]["head"]["revocation_epoch"]=0
    def inflate_recall(data):
        data["metrics"]["hybrid"]["recall_at_10"]=2
    def old_houston_correction(data):
        data["provider"]["houston_old_trail"].append(next(e for e in data["provider"]["houston_new_trail"] if e["kind"]=="corrects"))
    def revoked_prepared_index(data):
        data["prepared"]["revoked_status"]=data["prepared"]["reopened"]
    def inflate_posting_reuse(data):
        altered = data["refresh"]["updated"]["refresh"]
        altered["reused_works"],altered["tokenized_works"]=4,1
        data["refresh"]["reopened"]["refresh"] = altered.copy()
    checks = {}
    for mutation in (late_citation,collapse,early_source,stale_rights,inflate_recall,old_houston_correction,revoked_prepared_index,inflate_posting_reuse):
        changed = copy.deepcopy(payload)
        mutation(changed)
        with tempfile.TemporaryDirectory(prefix="citation-loom-control-") as temp:
            directory = pathlib.Path(temp)
            write(directory,changed)
            try:
                verify_bundle(directory,source)
            except InvalidEvidence as error:
                checks[mutation.__name__] = str(error)
                continue
        raise InvalidEvidence(f"semantic negative control unexpectedly accepted: {mutation.__name__}")
    return checks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command",required=True)
    capture = commands.add_parser("capture")
    capture.add_argument("binary",type=pathlib.Path)
    for cmd in (capture,commands.add_parser("verify")):
        cmd.add_argument("directory",type=pathlib.Path)
        cmd.add_argument("--source",required=True)
    args = parser.parse_args()
    if args.command=="capture":
        args.directory.mkdir(parents=True,exist_ok=True)
        write(args.directory,run(args.binary,args.source))
    payload = verify_bundle(args.directory,args.source)
    negative = controls(payload,args.source)
    summary = {"schema":SCHEMA,"source":args.source,"provider_stats":payload["provider"]["stats"],
               "ranking_intents":len(read("judgments.json")),"metrics":payload["metrics"],"negative_controls":negative}
    if args.command=="capture":
        (args.directory/"summary.json").write_bytes(bytes_of(summary))
    print(json.dumps(summary,indent=2))


if __name__ == "__main__":
    main()
