"""Run with python3 -m unittest discover -s pkg/pcbnew -p parity_oracle_test.py."""
import tempfile
import unittest
from pathlib import Path
from subprocess import CompletedProcess, TimeoutExpired
from unittest.mock import patch

from parity_oracle import fresh_output, plain


class NetlistInputs(unittest.TestCase):
    src = r"""(export (design (date "today"))
      (components (comp (ref "R1") (value "a  b")
        (property (name "Sheetfile") (value "sheet"))
        (variants
          (variant (name "A") (property (name "dnp") (value "1")))
          (variant (name "a") (fields (field (name "Value") "x (nets) \"y\"")))
          (variant (name "B") (property (name "exclude_from_sim") (value "0"))))))
      (nets (net (code "1") (name "n") (node (ref "R1") (pin "2") (pintype "passive")))))"""

    def test_only_last_matching_variant(self):
        changed = self.src.replace("x (nets)", "new")
        for which in ("", "< default >", "B"):
            self.assertEqual(plain(self.src, which), plain(changed, which))
        self.assertNotEqual(plain(self.src, "A"), plain(changed, "A"))
        self.assertEqual(plain(self.src, "A"), plain(self.src.replace("dnp", "other"), "a"))
        self.assertNotEqual(plain(self.src, "b"), plain(self.src.replace("exclude_from_sim", "other"), "b"))

    def test_fields_pins_and_layout(self):
        for old, new in (("today", "later"), ("sheet", "other"), ("passive", "input"), (") (", ")\n(")):
            self.assertEqual(plain(self.src), plain(self.src.replace(old, new)))
        for old, new in (("a  b", "a b"), ('pin "2"', 'pin "3"'), ('name "n"', 'name "other"')):
            self.assertNotEqual(plain(self.src), plain(self.src.replace(old, new)))

    def test_truncated_export(self):
        with self.assertRaises(ValueError):
            plain(self.src[:-1])

    @patch("parity_oracle.subprocess.run")
    def test_retained_output_is_never_reused(self, run):
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / "k.net"
            run.side_effect = [CompletedProcess([], 0, "", ""), CompletedProcess([], 1, "", ""), TimeoutExpired([], 120)]
            for _ in range(3):
                out.write_text(self.src)
                self.assertIsNone(fresh_output([], out, Path.read_text)[0])
                self.assertFalse(out.exists())
