#!/usr/bin/env python3
"""Collect bounded Crossref cursor pages without storing abstracts or credentials."""
import argparse
import datetime
import hashlib
import json
import os
import pathlib
import time
import urllib.error
import urllib.parse
import urllib.request

VENUES = {
    "physics": ["0031-9007", "2470-0010", "2469-9926"],
    "computing": ["2169-3536", "0001-0782", "0164-0925", "0167-739X"],
    "chemistry": ["0002-7863", "1433-7851", "1520-5126"],
    "medicine": ["0140-6736", "0028-4793", "0959-8138"],
    "earth-science": ["0094-8276", "2169-897X", "2169-8996", "2169-9011"],
    "mathematics": ["0022-247X", "0024-3795", "0002-9939", "0025-5718"],
}
SELECT = "DOI,title,author,container-title,ISSN,published,type,references-count"
ROOT = "https://api.crossref.org/works"
MAX_PAGE = 16 * 1024 * 1024
MAX_TOTAL = 768 * 1024 * 1024
ROWS = 700


def write_once(path, data):
    if path.exists():
        raise RuntimeError(f"refusing to overwrite {path}")
    temp = path.with_suffix(".tmp")
    with temp.open("wb") as file:
        file.write(data)
        file.flush()
        os.fsync(file.fileno())
    temp.replace(path)


def request(url):
    for attempt in range(5):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "CitationLoom/0.1 (metadata research; https://github.com/Aneesh495/citation-loom)"})
            with urllib.request.urlopen(req, timeout=30) as response:
                raw = response.read(MAX_PAGE + 1)
            if len(raw) > MAX_PAGE:
                raise RuntimeError("provider response exceeded page limit")
            return raw
        except (TimeoutError, urllib.error.URLError) as exc:
            if isinstance(exc, urllib.error.HTTPError) and exc.code not in (429, 500, 502, 503, 504):
                raise
            if attempt == 4:
                raise
            retry = exc.headers.get("Retry-After", "") if isinstance(exc, urllib.error.HTTPError) else ""
            time.sleep(min(60, max(2 ** (attempt + 1), int(retry) if retry.isdecimal() else 0)))
    raise RuntimeError("request retries exhausted")


def crawl(output, per_field, max_pages, fields, newest):
    output.mkdir(parents=True, exist_ok=True)
    total_bytes = sum(path.stat().st_size for path in output.glob("*/*.json"))
    downloaded = 0
    for subject in fields:
        issns = VENUES[subject]
        folder = output / subject
        folder.mkdir(exist_ok=True)
        cursor = "*"
        seen = set()
        for page in range(400):
            path = folder / f"{page:04}.json"
            if path.exists():
                captured = json.loads(path.read_bytes())
                message = captured["message"]
                requested = urllib.parse.parse_qs(urllib.parse.urlparse(captured["request"]).query)
                if requested.get("order") != ["desc" if newest else "asc"]:
                    raise RuntimeError("capture directory belongs to a different sort direction")
            else:
                if len(seen) >= per_field or downloaded == max_pages:
                    break
                filters = [f"issn:{issn}" for issn in issns]
                filters += ["type:journal-article", "until-created-date:2025-12-31"]
                query = urllib.parse.urlencode({
                    "filter": ",".join(filters),
                    "select": SELECT,
                    "sort": "created",
                    "order": "desc" if newest else "asc",
                    "rows": ROWS,
                    "cursor": cursor,
                })
                url = f"{ROOT}?{query}"
                raw = request(url)
                response = json.loads(raw)
                message = response["message"]
                captured = {
                    "source": ROOT,
                    "request": url,
                    "observed": datetime.datetime.now(datetime.timezone.utc).date().isoformat(),
                    "raw_sha256": hashlib.sha256(raw).hexdigest(),
                    "message": message,
                }
                data = json.dumps(captured, ensure_ascii=False, separators=(",", ":")).encode()
                if total_bytes + len(data) > MAX_TOTAL:
                    raise RuntimeError("capture storage limit reached")
                write_once(path, data)
                total_bytes += len(data)
                downloaded += 1
                time.sleep(1.15)
            items = message["items"]
            if page == 0:
                print(subject, "provider reported", message.get("total-results"), flush=True)
            seen.update(item["DOI"].lower() for item in items if item.get("title"))
            new_cursor = message.get("next-cursor")
            if len(items) < ROWS or not new_cursor or len(seen) >= per_field:
                break
            cursor = new_cursor
        print(subject, len(seen), "unique titled provider records", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=pathlib.Path)
    parser.add_argument("--per-field", type=int, default=51_000, choices=range(1, 100_001), metavar="1..100000")
    parser.add_argument("--max-pages", type=int, default=470, choices=range(1, 501), metavar="1..500")
    parser.add_argument("--only", action="append", choices=VENUES, help="limit a run to specified disciplines")
    parser.add_argument("--newest", action="store_true", help="crawl newest-created records first in a separate output directory")
    args = parser.parse_args()
    crawl(args.output, args.per_field, args.max_pages, args.only or VENUES, args.newest)


if __name__ == "__main__":
    main()
