#!/usr/bin/env python3
"""Independently inspect provider bytes for the named historical and version cases."""
import argparse
import hashlib
import json
import pathlib
import xml.etree.ElementTree as ET

XLINK = "{http://www.w3.org/1999/xlink}href"


def local(node):
    return node.tag.rsplit("}",1)[-1]


def collect(node, tag):
    return [child for child in node.iter() if local(child)==tag]


def text(node):
    return " ".join("".join(node.itertext()).split())


def jats(raw):
    root=ET.fromstring(raw)
    article=collect(root,"article")[0]
    meta=collect(article,"article-meta")[0]
    ids={node.get("pub-id-type"):text(node) for node in collect(meta,"article-id")}
    dates=[]
    for date in collect(meta,"pub-date"):
        parts={local(node):text(node) for node in date}
        if all(k in parts for k in ("year","month","day")):
            dates.append(f'{int(parts["year"]):04d}-{int(parts["month"]):02d}-{int(parts["day"]):02d}')
    links=[(n.get("related-article-type"),n.get(XLINK)) for n in collect(meta,"related-article")]
    licenses=[n.get(XLINK) for n in collect(meta,"license")]
    citations=[text(n) for n in collect(article,"pub-id") if n.get("pub-id-type")=="doi"]
    return {"ids":ids,"full_dates":dates,"relations":links,"licenses":licenses,
            "doi_references":len(set(citations))}


def atom(raw):
    root=ET.fromstring(raw)
    entry=collect(root,"entry")[0]
    return {field:text(collect(entry,field)[0]) for field in ("id","title","published","updated")}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures",type=pathlib.Path)
    parser.add_argument("output",type=pathlib.Path)
    args=parser.parse_args()
    proof={}
    for record in json.loads((args.captures/"manifest.json").read_bytes()):
        path=(args.captures/record["file"]).resolve()
        if path.parent!=args.captures.resolve():
            raise RuntimeError("capture escapes directory")
        raw=path.read_bytes()
        checksum=hashlib.sha256(raw).hexdigest()
        if checksum!=record["sha256"]:
            raise RuntimeError(f"raw bytes changed for {path.name}")
        if record["provider"]=="pmc":
            parsed=jats(raw)
        elif record["provider"]=="arxiv":
            parsed=atom(raw)
        elif record["provider"]=="openalex":
            payload=json.loads(raw)
            parsed={key:payload[key] for key in ("id","doi","publication_date","type","referenced_works")}
        else:
            items=json.loads(raw)["message"]["items"]
            parsed={"records":len(items),"sample_doi":items[0]["DOI"],"sample_title":items[0]["title"][0]}
        proof[path.name]={"input":record,"observed":parsed}
    original=proof["city-analogues-pmc.xml"]["observed"]
    correction=proof["city-correction-pmc.xml"]["observed"]
    old=proof["attention-v1.xml"]["observed"]
    new=proof["attention-v7.xml"]["observed"]
    openalex=proof["city-analogues-correction-openalex.json"]["observed"]
    assert original["ids"]["doi"]=="10.1371/journal.pone.0217592"
    assert correction["ids"]["doi"]=="10.1371/journal.pone.0224120"
    assert "2019-07-10" in original["full_dates"] and "2019-10-16" in correction["full_dates"]
    assert ("corrected-article","PMC6619606") in correction["relations"]
    assert "http://creativecommons.org/licenses/by/4.0/" in original["licenses"]
    assert original["doi_references"]>0
    assert old["id"].endswith("1706.03762v1") and new["id"].endswith("1706.03762v7")
    assert old["updated"]<new["updated"]
    assert "https://openalex.org/W2960633364" in openalex["referenced_works"]
    houston = proof["houston-original.xml"]["observed"]
    notice = proof["houston-correction.xml"]["observed"]
    assert houston["ids"]["doi"] == "10.1371/journal.pone.0148890"
    assert notice["ids"]["doi"] == "10.1371/journal.pone.0151226"
    assert "2016-02-10" in houston["full_dates"] and "2016-03-18" in notice["full_dates"]
    assert ("corrected-article", "PMC4749320") in notice["relations"]
    assert "http://creativecommons.org/licenses/by/4.0/" in houston["licenses"]
    args.output.write_text(json.dumps({"schema":1,"captures":proof},ensure_ascii=False,indent=2)+"\n")


if __name__=="__main__":
    main()
