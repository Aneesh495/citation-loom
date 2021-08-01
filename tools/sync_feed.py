#!/usr/bin/env python3
"""Fetch a bounded, resumable metadata feed and commit pages through the Rust CLI."""
import argparse
import datetime
import hashlib
import json
import os
import pathlib
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

PROVIDERS = {
    "crossref": ("https://api.crossref.org/works", 1.2),
    "openalex": ("https://api.openalex.org/works", 1.2),
}
MAX_BYTES = 16 * 1024 * 1024
CROSSREF_FIELDS = "DOI,title,author,ISSN,container-title,published,type,reference,license,update-to,relation"
OPENALEX_FIELDS = "id,display_name,doi,ids,authorships,primary_location,open_access,best_oa_location,referenced_works,publication_date,publication_year,primary_topic,type,is_retracted"


def request(base, query):
    url = base + "?" + urllib.parse.urlencode(query)
    for attempt in range(4):
        try:
            req = urllib.request.Request(url,headers={"User-Agent":"CitationLoom/0.1 (https://github.com/Aneesh495/citation-loom)"})
            with urllib.request.urlopen(req,timeout=25) as response:
                raw = response.read(MAX_BYTES+1)
            if len(raw)>MAX_BYTES:
                raise RuntimeError("provider page exceeds 16 MiB")
            return raw
        except urllib.error.HTTPError as exc:
            if exc.code not in (429,500,502,503,504) or attempt==3:
                raise RuntimeError(f"provider returned HTTP {exc.code}; checkpoint preserved") from None
            retry = exc.headers.get("Retry-After","")
            wait = int(retry) if retry.isdecimal() else 2 ** (attempt+1)
            time.sleep(min(60,max(2,wait)))
        except (TimeoutError,urllib.error.URLError):
            if attempt==3:
                raise RuntimeError("provider request failed; checkpoint preserved") from None
            time.sleep(2 ** (attempt+1))
    raise RuntimeError("provider retry budget exhausted")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("provider",choices=PROVIDERS)
    parser.add_argument("--filter",required=True,help="provider-specific, fixed feed filter")
    parser.add_argument("--db",type=pathlib.Path,required=True)
    parser.add_argument("--binary",type=pathlib.Path,default=pathlib.Path("target/release/citation-loom"))
    parser.add_argument("--pages",type=int,default=1)
    parser.add_argument("--rows",type=int,default=50)
    parser.add_argument("--subject")
    args=parser.parse_args()
    if not 1<=args.pages<=50 or not 1<=args.rows<=100 or len(args.filter)>500:
        parser.error("use 1 to 50 pages, 1 to 100 rows, and a filter of at most 500 characters")
    base,interval=PROVIDERS[args.provider]
    identity=json.dumps([1,args.provider,args.filter,args.rows,args.subject],separators=(",",":"))
    feed=f"{args.provider}:{hashlib.sha256(identity.encode()).hexdigest()}"
    command=[str(args.binary.resolve()),"--db",str(args.db)]
    read=subprocess.check_output([*command,"checkpoint",feed])
    previous=json.loads(read)["cursor"]
    key=os.environ.get("OPENALEX_API_KEY")
    if args.provider=="openalex" and args.pages>1 and not key:
        parser.error("OpenAlex cursor paging past page one requires OPENALEX_API_KEY")
    if previous=="end":
        print(json.dumps({"feed":feed,"status":"complete"}))
        return
    with tempfile.TemporaryDirectory(prefix="citation-loom-feed-") as directory:
        path=pathlib.Path(directory)/"page.json"
        for _ in range(args.pages):
            query={"filter":args.filter,"cursor":previous or "*"}
            if args.provider=="crossref":
                query.update({"rows":args.rows,"select":CROSSREF_FIELDS,"sort":"indexed","order":"asc"})
            else:
                query.update({"per-page":args.rows,"select":OPENALEX_FIELDS})
                if key:
                    query["api_key"]=key
            raw=request(base,query)
            response=json.loads(raw)
            if args.provider=="crossref":
                message=response.get("message",{})
                records=message.get("items")
                target=message.get("next-cursor")
            else:
                records=response.get("results")
                target=response.get("meta",{}).get("next_cursor")
            if not isinstance(records,list):
                raise RuntimeError("provider did not return a work list; checkpoint preserved")
            # Crossref can repeat the same cursor token for successive pages.
            next_cursor=target if target and len(records)==args.rows else "end"
            path.write_bytes(raw)
            observed=datetime.datetime.now(datetime.timezone.utc).date().isoformat()
            ingest=[*command,"provider",args.provider,str(path),"--source",base,"--observed",observed,
                    "--feed",feed,"--next",next_cursor]
            if previous:
                ingest+=["--expected",previous]
            if args.subject:
                ingest+=["--subject",args.subject]
            output=json.loads(subprocess.check_output(ingest))
            output.pop("next",None)
            print(json.dumps({"feed":feed,"complete":next_cursor=="end",**output}),flush=True)
            if next_cursor=="end":
                break
            previous=next_cursor
            time.sleep(interval)


if __name__=="__main__":
    main()
