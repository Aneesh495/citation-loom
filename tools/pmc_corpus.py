#!/usr/bin/env python3
"""Capture a bounded licensed PMC sample and import it through the production CLI."""
import argparse
import datetime
import gzip
import hashlib
import json
import os
import pathlib
import subprocess
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

BASE = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils"
QUERY = (
    '("urban heat island"[Title] OR "urban climate"[Title] OR "climate change"[Title] OR '
    '"land use change"[Title] OR "flood risk"[Title] OR "renewable energy"[Title] OR '
    '"heat wave"[Title] OR "solar photovoltaic"[Title]) AND '
    '("cc by license"[filter] OR "cc0 license"[filter]) AND '
    '("2000/01/01"[PDAT] : "2025/12/31"[PDAT]) NOT (virus[Title] OR pathogen[Title] OR outbreak[Title])'
)
PAGE_SIZE = 40
MAX_COUNT = 3200
MAX_REQUESTS = 94
MAX_RESPONSE = 16 * 1024 * 1024
MAX_CAPTURE = 480 * 1024 * 1024


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def url(operation, **params):
    return f"{BASE}/{operation}.fcgi?" + urllib.parse.urlencode({"db": "pmc", **params})


def atomic(path, data):
    temp = path.with_suffix(path.suffix + ".tmp")
    with temp.open("wb") as file:
        file.write(data)
        file.flush()
        os.fsync(file.fileno())
    temp.replace(path)


def json_write(path, data):
    atomic(path, json.dumps(data, indent=2, ensure_ascii=False).encode() + b"\n")


class Client:
    def __init__(self):
        self.attempts = 0
        self.failures = []

    def get(self, target):
        for attempt in range(3):
            self.attempts += 1
            if self.attempts > MAX_REQUESTS:
                raise RuntimeError("PMC request budget exhausted")
            request = urllib.request.Request(target, headers={
                "User-Agent": "CitationLoom/0.1 (https://github.com/Aneesh495/citation-loom)",
                "Accept-Encoding": "gzip",
            })
            try:
                with urllib.request.urlopen(request, timeout=30) as response:
                    if response.headers.get("Content-Encoding") == "gzip":
                        with gzip.GzipFile(fileobj=response) as compressed:
                            data = compressed.read(MAX_RESPONSE + 1)
                    else:
                        data = response.read(MAX_RESPONSE + 1)
                if len(data) > MAX_RESPONSE:
                    raise RuntimeError("PMC response exceeds 16 MiB")
                time.sleep(0.6)
                return data
            except (urllib.error.URLError, TimeoutError) as error:
                status = error.code if isinstance(error, urllib.error.HTTPError) else None
                self.failures.append({"url": target, "status": status, "reason": str(error)})
                if attempt == 2 or status not in (None, 429, 500, 502, 503, 504):
                    raise
                wait = error.headers.get("Retry-After", "") if isinstance(error, urllib.error.HTTPError) else ""
                time.sleep(min(60, max(2 ** (attempt + 1), int(wait) if wait.isdecimal() else 0)))
        raise RuntimeError("PMC retries exhausted")


def selection(directory):
    document = json.loads((directory / "selection.json").read_bytes())
    raw = (directory / "esearch.json").read_bytes()
    ids = json.loads(raw)["esearchresult"]["idlist"]
    if document["sha256"] != sha256(raw) or document["ids"] != ids:
        raise RuntimeError("PMC selection changed")
    if not ids or len(ids) != len(set(ids)) or len(ids) > MAX_COUNT or not all(x.isdecimal() and len(x) <= 12 for x in ids):
        raise RuntimeError("provider search yielded invalid IDs")
    return document


def materialize(directory, limit):
    directory.mkdir(parents=True, exist_ok=True)
    client = Client()
    search_file = directory / "esearch.json"
    search_url = url("esearch", term=QUERY, retmax=limit, retmode="json")
    try:
        request_file = directory / "request.json"
        if request_file.exists() and json.loads(request_file.read_bytes()) != search_url:
            raise RuntimeError("resume uses a different PMC selection limit")
        if not request_file.exists():
            json_write(request_file, search_url)
        if not search_file.exists():
            data = client.get(search_url)
            json.loads(data)["esearchresult"]
            atomic(search_file, data)
        if not (directory / "selection.json").exists():
            data = search_file.read_bytes()
            found = json.loads(data)["esearchresult"]
            json_write(directory / "selection.json", {
                "source": search_url, "sha256": sha256(data), "ids": found["idlist"],
                "provider_count": int(found["count"]),
            })
        manifest = selection(directory)
        if manifest["source"] != search_url:
            raise RuntimeError("resume uses a different PMC selection limit")
        total = sum(path.stat().st_size for path in directory.glob("*.xml"))
        for batch, ids in enumerate(chunks(manifest["ids"])):
            raw = directory / f"{batch:03}.xml"
            receipt = directory / f"{batch:03}.json"
            if receipt.exists():
                check_page(raw, receipt, ids)
                continue
            request = url("efetch", id=",".join(ids), retmode="xml")
            data = client.get(request)
            root = ET.fromstring(data)
            if root.tag.rsplit("}", 1)[-1] != "pmc-articleset":
                raise RuntimeError("PMC EFetch response was not an article set")
            if total + len(data) > MAX_CAPTURE:
                raise RuntimeError("PMC capture reached 480 MiB")
            atomic(raw, data)
            observed = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
            json_write(receipt, {"url": request, "observed": observed, "sha256": sha256(data), "bytes": len(data), "ids": ids})
            total += len(data)
            print(f"captured page {batch + 1}, {len(data)} bytes, {total} cumulative", flush=True)
    finally:
        json_write(directory / "network.json", {"attempts": client.attempts, "failures": client.failures})


def chunks(ids):
    return (ids[start:start + PAGE_SIZE] for start in range(0, len(ids), PAGE_SIZE))


def check_page(raw, receipt, ids):
    data = raw.read_bytes()
    record = json.loads(receipt.read_bytes())
    request = url("efetch", id=",".join(ids), retmode="xml")
    if record["ids"] != ids or record["url"] != request or record["bytes"] != len(data) or record["sha256"] != sha256(data):
        raise RuntimeError(f"PMC page changed: {raw.name}")
    return record


def ingest(binary, db, directory, subject):
    manifest = selection(directory)
    feed = "pmc-efetch-v1:" + sha256(json.dumps([manifest["sha256"], subject]).encode())
    invoke = [str(binary.resolve()), "--db", str(db)]
    def run(*args):
        return json.loads(subprocess.check_output([*invoke, *map(str, args)], timeout=90))
    saved = run("checkpoint", feed)["cursor"]
    stats = []
    ready = saved is None
    for batch, ids in enumerate(chunks(manifest["ids"])):
        raw = directory / f"{batch:03}.xml"
        receipt = directory / f"{batch:03}.json"
        page = check_page(raw, receipt, ids)
        cursor = f"{batch:03}:{page['sha256']}"
        if not ready:
            if saved == cursor:
                ready = True
            continue
        args = ["provider", "pmc", raw, "--source", page["url"], "--observed", page["observed"],
                "--subject", subject, "--feed", feed, "--next", cursor]
        if saved is not None:
            args += ["--expected", saved]
        result = run(*args)
        stats.append(result)
        saved = cursor
    if not ready:
        raise RuntimeError("PMC ledger checkpoint is missing from the capture")
    print(json.dumps({"batches": stats, "last": saved, "selected": len(manifest["ids"]),
                      "selection_sha256": manifest["sha256"], "stats": run("stats")}, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    capture = commands.add_parser("capture")
    capture.add_argument("directory", type=pathlib.Path)
    capture.add_argument("--limit", type=int, default=2800)
    index = commands.add_parser("ingest")
    index.add_argument("directory", type=pathlib.Path)
    index.add_argument("binary", type=pathlib.Path)
    index.add_argument("db", type=pathlib.Path)
    index.add_argument("--subject", default="climate-and-energy")
    args = parser.parse_args()
    if args.command == "capture":
        if not 1 <= args.limit <= MAX_COUNT:
            parser.error(f"use a selection limit of 1 to {MAX_COUNT}")
        materialize(args.directory, args.limit)
    else:
        ingest(args.binary, args.db, args.directory, args.subject)


if __name__ == "__main__":
    main()
