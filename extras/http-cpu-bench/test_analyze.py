import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class AnalyzerTest(unittest.TestCase):
    def analyze(self, stacks, *args):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cpu.collapsed"
            path.write_text(stacks)
            return subprocess.check_output(
                [sys.executable, Path(__file__).with_name("analyze.py"), path, *args],
                text=True,
            )

    def test_idle_stacks_excluded_from_all_reports(self):
        report = self.analyze(
            "HTTPHC5Impl;kevent 85\ncvwait;work 5\nHTTPHC5Impl;work 6\nother 4\n",
            "--incl=HTTPHC5Impl", "--leaf-pattern", "work",
        )
        self.assertIn("total=100 busy=10", report)
        self.assertEqual(4, report.count("60.0%busy"))
        self.assertNotIn("busy kevent", report)

    def test_no_busy_samples(self):
        for stacks in ("", "kevent 2\ncvwait 3\n"):
            self.assertIn("busy=0", self.analyze(stacks))
