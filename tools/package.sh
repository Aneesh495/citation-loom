#!/usr/bin/env bash
set -euo pipefail
binary="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
evidence="$(cd "$2" && pwd)"
source="$(git rev-parse HEAD)"
version="$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)"
tag="${LOOM_TAG:-v${version}-preview.3}"
if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-preview\.[0-9]+)?$ ]]; then
  echo "Invalid release tag" >&2
  exit 1
fi
platform="$(uname -s | tr '[:upper:]' '[:lower:]')-$(uname -m)"
name="citation-loom-${tag}-${platform}"
destination="${LOOM_DIST:-dist}"
mkdir -p "$destination"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
python3 tools/acceptance.py verify "$evidence" --source "$source" > "$scratch/verified.json"
mkdir -p "$scratch/$name"
cp "$binary" "$scratch/$name/citation-loom"
cp README.md LICENSE "$scratch/$name/"
cp -R docs "$scratch/$name/docs"
printf '%s\n' "$source" > "$scratch/$name/SOURCE_SHA"
tar -C "$scratch" -czf "$destination/$name.tar.gz" "$name"
mkdir "$scratch/replay"
tar -C "$scratch/replay" -xzf "$destination/$name.tar.gz"
(
  cd "$scratch/replay/$name"
  test "$(cat SOURCE_SHA)" = "$source"
  test -f docs/operations.md
  test -f docs/diagrams/postings.svg
  ./citation-loom demo > "$evidence/install.json"
  ./citation-loom index prepare --as-of 2019-10-01 > "$evidence/prepared-install.json"
  ./citation-loom index status --as-of 2019-10-01 > "$evidence/prepared-replay.json"
  cmp "$evidence/prepared-install.json" "$evidence/prepared-replay.json"
  ./citation-loom search 'title:"city analogues"' --as-of 2019-10-01 > "$evidence/historical-replay.json"
  python3 - "$evidence/historical-replay.json" <<'PY'
import json
import sys
with open(sys.argv[1]) as f:
    outcome=json.load(f)
assert outcome["as_of"]=="2019-10-01"
assert outcome["total"]==1
assert outcome["hits"][0]["id"]=="doi:10.1371/journal.pone.0217592"
PY
  if ./citation-loom search 'year:2024..2020' > /dev/null 2> "$evidence/invalid-query.txt"; then
    exit 1
  fi
)
tar -C "$evidence" -czf "$destination/$name-evidence.tar.gz" .
(
  cd "$destination"
  shasum -a 256 "$name.tar.gz" "$name-evidence.tar.gz" > "$name-SHA256SUMS"
  shasum -a 256 -c "$name-SHA256SUMS"
)
