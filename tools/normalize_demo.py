#!/usr/bin/env python3
"""Normalize pinned provider captures through the production Rust parsers."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import tempfile

TIMELINE = {"arxiv", "pmc"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=pathlib.Path)
    parser.add_argument("captures", type=pathlib.Path)
    parser.add_argument("output", type=pathlib.Path)
    args = parser.parse_args()
    manifest = json.loads((args.captures / "manifest.json").read_bytes())
    result = []
    with tempfile.TemporaryDirectory(prefix="citation-loom-normalize-") as temp:
        for receipt in manifest:
            file = args.captures / receipt["file"]
            if file.resolve().parent != args.captures.resolve():
                raise ValueError(f"capture path escapes directory: {file}")
            if hashlib.sha256(file.read_bytes()).hexdigest() != receipt["sha256"]:
                raise ValueError(f"capture SHA-256 differs: {file}")
            command = [str(args.binary.resolve()), "--db", str(pathlib.Path(temp) / "ledger.db"),
                       "provider", receipt["provider"], str(file), "--source", receipt["source"],
                       "--observed", receipt["observed"], "--subject", receipt["subject"], "--dry-run"]
            if receipt["provider"] in TIMELINE:
                command.append("--published-timeline")
            parsed = json.loads(subprocess.check_output(command))
            print(file.name, parsed["input_records"], len(parsed["events"]), parsed["skipped"], flush=True)
            result.extend(parsed["events"])
    result.sort(key=lambda event: (event["key"], event["receipt"]["effective_at"] or ""))
    args.output.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")


if __name__ == "__main__":
    main()
