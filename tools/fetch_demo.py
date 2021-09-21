#!/usr/bin/env python3
"""Capture selected metadata and public repository policy inputs for the demo."""
import argparse
import datetime
import hashlib
import json
import pathlib
import subprocess
import time
import urllib.parse

FIELDS = "DOI,title,type,author,ISSN,container-title,published,published-online,published-print,created,deposited,reference,update-to,relation,license"
OPENALEX_FIELDS = "id,display_name,doi,ids,authorships,primary_location,open_access,best_oa_location,referenced_works,publication_date,publication_year,primary_topic,type,is_retracted"
FOCUS = [
    ("city-analogues", "10.1371/journal.pone.0217592", "climate"),
    ("city-analogues-correction", "10.1371/journal.pone.0224120", "climate"),
    ("houston", "10.1371/journal.pone.0148890", "climate"),
    ("houston-correction", "10.1371/journal.pone.0151226", "climate"),
    ("canopy", "10.1371/journal.pone.0228499", "climate"),
    ("bm25", "10.1561/1500000019", "computing"),
    ("pagerank", "10.1016/s0169-7552(98)00110-x", "computing"),
    ("transformers", "10.48550/arxiv.1706.03762", "computing"),
]
TOPICS = {
    "urban-climate": ("urban heat island tree canopy", "climate"),
    "earth": ("glacial isostatic adjustment sea level", "earth-science"),
    "physics": ("quantum hall conductance edge states", "physics"),
    "math": ("sparse regularization inverse problems", "mathematics"),
    "chemistry": ("photocatalytic water splitting hydrogen", "chemistry"),
    "medicine": ("sleep duration cardiovascular mortality cohort", "medicine"),
    "retrieval": ("information retrieval ranking citation graph", "computing"),
}


def url(base, **params):
    return base + "?" + urllib.parse.urlencode(params)


def crossref(doi):
    # Crossref only accepts select on list endpoints.
    return url("https://api.crossref.org/works", filter="doi:" + doi, rows=1, select=FIELDS)


def capture(destination):
    destination.mkdir(parents=True, exist_ok=True)
    sources = [(name, "crossref", subject, crossref(doi), "json") for name, doi, subject in FOCUS]
    for name, (query, subject) in TOPICS.items():
        sources.append((name, "crossref", subject, url("https://api.crossref.org/works", **{
            "query.bibliographic": query, "rows": 18, "filter": "type:journal-article",
            "select": "DOI,title,type,author,ISSN,container-title,published,license",
        }), "json"))
    for name, doi, subject in FOCUS[:2]:
        sources.append((name + "-openalex", "openalex", subject, url(
            "https://api.openalex.org/works/https://doi.org/" + doi, select=OPENALEX_FIELDS,
        ), "json"))
    sources += [
        ("attention-v1", "arxiv", "computing", url("https://export.arxiv.org/api/query", id_list="1706.03762v1"), "xml"),
        ("attention-v7", "arxiv", "computing", url("https://export.arxiv.org/api/query", id_list="1706.03762v7"), "xml"),
        ("houston-original", "pmc", "climate", url(
            "https://pmc.ncbi.nlm.nih.gov/api/oai/v1/mh/", verb="GetRecord",
            metadataPrefix="pmc", identifier="oai:pubmedcentral.nih.gov:4749320"), "xml"),
        ("houston-correction", "pmc", "climate", url(
            "https://pmc.ncbi.nlm.nih.gov/api/oai/v1/mh/", verb="GetRecord",
            metadataPrefix="pmc", identifier="oai:pubmedcentral.nih.gov:4798785"), "xml"),
        ("city-analogues-pmc", "pmc", "climate",url(
            "https://pmc.ncbi.nlm.nih.gov/api/oai/v1/mh/", verb="GetRecord",
            metadataPrefix="pmc", identifier="oai:pubmedcentral.nih.gov:6619606"), "xml"),
        ("city-correction-pmc", "pmc", "climate",url(
            "https://pmc.ncbi.nlm.nih.gov/api/oai/v1/mh/", verb="GetRecord",
            metadataPrefix="pmc", identifier="oai:pubmedcentral.nih.gov:6795430"), "xml"),
    ]
    manifest = []
    outcomes = []
    for name, provider, subject, source, suffix in sources:
        filename = f"{name}.{suffix}"
        file = destination / filename
        try:
            if not file.exists():
                raw = subprocess.check_output(["curl", "--fail", "--silent", "--show-error", "--max-time", "25",
                                               "--max-filesize", "4194304", source])
                if suffix == "json":
                    data = json.loads(raw)
                    if provider == "crossref" and not data["message"]["items"]:
                        raise ValueError("empty Crossref response")
                file.write_bytes(raw)
                time.sleep(3.1 if provider == "arxiv" else 1.1)
            raw = file.read_bytes()
            manifest.append({"file": filename, "provider": provider, "subject": subject, "source": source,
                             "sha256": hashlib.sha256(raw).hexdigest(),
                             "observed": datetime.datetime.fromtimestamp(file.stat().st_mtime,
                                             datetime.timezone.utc).date().isoformat()})
            print("captured", name, len(raw), flush=True)
        except (subprocess.SubprocessError, ValueError, KeyError, OSError) as error:
            outcomes.append({"name": name, "source": source, "reason": str(error)})
            print("failed", name, error, flush=True)
            time.sleep(1.2)
    (destination / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (destination / "failed.json").write_text(json.dumps(outcomes, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=pathlib.Path)
    capture(parser.parse_args().destination)
