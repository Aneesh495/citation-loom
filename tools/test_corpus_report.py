"""Capture inventory rejects nonregular inputs before consuming bytes."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from corpus_report import inventory


class InventoryTests(unittest.TestCase):
    def test_rejects_symlinked_capture_and_field(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            field = root / "capture" / "math"
            field.mkdir(parents=True)
            raw = {
                "source":"https://api.crossref.org/works", "message":{"items":[]},
                "raw_sha256":"example", "request":{}
            }
            outside = root / "outside.json"
            outside.write_text(json.dumps(raw))
            (field / "page.json").symlink_to(outside)
            with self.assertRaisesRegex(RuntimeError, "symlink"):
                inventory(root / "capture")
            (field / "page.json").unlink()
            (field / "page.json").write_text(json.dumps(raw))
            field.rename(root / "actual-field")
            field.symlink_to(root / "actual-field", target_is_directory=True)
            with self.assertRaisesRegex(RuntimeError, "symlink"):
                inventory(root / "capture")

    @unittest.skipUnless(hasattr(os,"mkfifo"),"POSIX FIFO required")
    def test_named_pipe_never_waits_for_a_writer(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            field = root / "math"
            field.mkdir()
            os.mkfifo(field / "page.json")
            result = subprocess.run([sys.executable, "-c",
                "from corpus_report import inventory; from pathlib import Path; import sys; inventory(Path(sys.argv[1]))",
                str(root)], cwd=Path(__file__).resolve().parent, capture_output=True, timeout=3)
            self.assertNotEqual(result.returncode,0)
            self.assertIn(b"regular",result.stderr)

    def test_oversized_file_rejected_before_read_bytes(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            field = root / "math"
            field.mkdir()
            (field / "page.json").write_bytes(b"x"*100)
            with patch("corpus_report.MAX_PAGE_BYTES",32), patch.object(Path,"read_bytes",side_effect=AssertionError("unbounded read")):
                with self.assertRaisesRegex(RuntimeError,"oversized"):
                    inventory(root)

    def test_regular_capture_preserves_inventory_and_doi_deduplication(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            field = root / "math"
            field.mkdir()
            data = {"source":"https://api.crossref.org/works",
                    "message":{"items":[{"title":["a"],"DOI":"10.0/A"},
                                        {"title":["duplicate"],"DOI":"10.0/a"}]},
                    "raw_sha256":"source","request":{}}
            path=field/"page.json"
            path.write_text(json.dumps(data))
            files, subjects, unique = inventory(root)
            self.assertEqual(unique,1)
            self.assertEqual(subjects["math"],{"raw_rows":2,"unique_titled_dois":1})
            self.assertEqual(files["math/page.json"]["rows"],2)
