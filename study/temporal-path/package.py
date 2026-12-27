#!/usr/bin/env python3
"""Deterministic standalone source ZIP for the temporal integer-event study."""
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED
import sys

ROOT = Path(__file__).resolve().parents[2]
FILES = (
    "src/temporal_path_study.rs",
    "docs/research/temporal-path-study.md",
    "study/temporal-path/main.rs",
    "study/temporal-path/package.py",
    "study/temporal-path/acceptance.py",
)

def build(destination):
    with ZipFile(destination, "w", compression=ZIP_DEFLATED, compresslevel=9) as z:
        for name in sorted(FILES):
            info = ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            info.compress_type = ZIP_DEFLATED
            z.writestr(info, (ROOT / name).read_bytes(), compress_type=ZIP_DEFLATED, compresslevel=9)

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: package.py OUTPUT.zip")
    build(sys.argv[1])
