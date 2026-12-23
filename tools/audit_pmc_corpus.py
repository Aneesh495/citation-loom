#!/usr/bin/env python3
"""Independently match each saved PMC abstract with rights and its raw XML receipt."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import sqlite3
from urllib.parse import urlparse
from xml.etree import ElementTree as ET

ALLOWED = {
    "publicdomain/zero/1.0": "cc0",
    "publicdomain/mark/1.0": "public_domain",
    "licenses/by/4.0": "cc_by4",
    "licenses/by-sa/4.0": "cc_by_sa4",
}
XLINK = "{http://www.w3.org/1999/xlink}href"


def hash_bytes(data):
    return hashlib.sha256(data).hexdigest()


def tag(node):
    return node.tag.rsplit("}", 1)[-1]


def children(node, name):
    return [item for item in node if tag(item) == name]


def first(node, name):
    return next(iter(children(node, name)), None)


def normalize(node):
    return " ".join("".join(node.itertext()).split())


def known_license(uri):
    parsed = urlparse(uri)
    if parsed.scheme not in ("http", "https") or parsed.hostname not in (
        "creativecommons.org", "www.creativecommons.org",
    ) or parsed.username or parsed.password:
        return None
    return ALLOWED.get(parsed.path.strip("/"))


def license_statement(meta):
    permissions = first(meta, "permissions")
    if permissions is None:
        return None
    assert all(tag(i) != "license_ref" for i in permissions)
    available = set()
    for license in children(permissions, "license"):
        uri = license.get(XLINK) or license.get("href")
        if uri is None:
            paragraph = first(license, "license-p")
            ext = first(paragraph, "ext-link") if paragraph is not None else None
            uri = ext.get(XLINK) if ext is not None else None
        raw = [uri] if uri else []
        ref = first(license, "license_ref")
        if ref is not None:
            raw.append(normalize(ref))
        found = {known_license(value) for value in raw}
        if not found or None in found:
            return None
        available.update(found)
    return next(iter(available)) if len(available) == 1 else None


def articles(page):
    root = ET.fromstring(page)
    if tag(root) != "pmc-articleset":
        raise RuntimeError("expected EFetch PMC article set")
    for article in children(root, "article"):
        front = first(article, "front")
        meta = first(front, "article-meta") if front is not None else None
        if meta is None:
            continue
        for identity in children(meta, "article-id"):
            if identity.get("pub-id-type") in ("pmc", "pmcid"):
                yield "pmc:PMC"+normalize(identity).removeprefix("PMC"), meta
                break


def audit(directory, db):
    receipts = {}
    actual = {}
    with sqlite3.connect(db.resolve().as_uri()+"?mode=ro", uri=True) as sql:
        for payload, in sql.execute("SELECT payload FROM events WHERE key LIKE 'pmc:PMC%'"):
            event = json.loads(payload)
            receipt = event["receipt"]
            if "eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi" not in receipt["source"]:
                continue
            binding = (event["key"], receipt["raw_sha256"])
            if binding in actual:
                raise RuntimeError(f"duplicated normalized assertion: {event['key']}")
            actual[binding] = event
    stats = Counter()
    licenses = Counter()
    checked = set()
    for path in sorted(directory.glob("*.xml")):
        raw = path.read_bytes()
        digest = hash_bytes(raw)
        receipt = json.loads(path.with_suffix(".json").read_bytes())
        if receipt["sha256"] != digest or receipt["bytes"] != len(raw):
            raise RuntimeError(f"captured bytes changed: {path.name}")
        receipts[path.name] = receipt
        for key, meta in articles(raw):
            stats["provider_articles"] += 1
            binding = (key, digest)
            event = actual.get(binding)
            if event is None:
                stats["unindexed_articles"] += 1
                continue
            checked.add(binding)
            source = event["receipt"]
            if source["source"] != receipt["url"] or source["observed_at"] != receipt["observed"]:
                raise RuntimeError(f"source receipt drift for {key}")
            text = event["record"]["text"]
            if text is None:
                stats["accepted_metadata_only"] += 1
                continue
            assert source["provider"] == "pmc" and text["source"] == source["source"]
            assert text["kind"] == "abstract" and license_statement(meta) == text["license"], key
            abstract = first(meta, "abstract")
            assert abstract is not None, key
            source_paragraphs = {normalize(p) for p in abstract.iter() if tag(p) == "p"}
            extracted = text["text"].split("\n\n")
            assert all(p and p in source_paragraphs for p in extracted), key
            stats["abstract_paragraphs"] += len(extracted)
            stats["accepted_licensed_abstracts"] += 1
            licenses[text["license"]] += 1
    if checked != actual.keys():
        raise RuntimeError("a ledger assertion lacks its matching provider record")
    return {"counts": dict(stats),"licenses": dict(licenses),"pages": receipts,
            "selection": json.loads((directory / "selection.json").read_bytes()),
            "network": json.loads((directory / "network.json").read_bytes())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("db", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--source", required=True)
    args = parser.parse_args()
    result = audit(args.capture, args.db)
    result.update({"schema": 1, "source": args.source})
    args.output.write_text(json.dumps(result, indent=2)+"\n")
    print(json.dumps({"counts": result["counts"], "licenses": result["licenses"]}, indent=2))


if __name__ == "__main__":
    main()
