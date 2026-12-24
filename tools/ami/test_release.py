"""Exercise the local/CI entry point without AWS or network calls."""

from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("release.sh")


class ReleaseTest(unittest.TestCase):
    def run_release(self, fail_second=False):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        out = root / "evidence"
        (root / "release.sh").write_bytes(SCRIPT.read_bytes())
        client = root / "bt"
        client.write_text("#!/bin/sh\necho 'bt 0.3.0'\n")
        client.chmod(0o700)
        (root / "build.py").write_text("""
import sys
from pathlib import Path
args = sys.argv
assert args[1] == "0.3.0"
assert Path(args[args.index("--client")+1]).name == "bt"
out = Path(args[args.index("--output")+1])
out.mkdir()
size = args[args.index("--test-size")+1]
if size == "c8g.medium":
    assert "--retest" not in args
    (out / "ledger.json").write_text("candidate")
else:
    assert size == "t4g.medium"
    assert Path(args[args.index("--retest")+1]).read_text() == "candidate"
    if (out.parent.parent / "fail").exists():
        sys.exit(1)
(out / "PASS").touch()
""")
        if fail_second:
            (root / "fail").touch()
        result = subprocess.run(
            ["bash", root / "release.sh", "0.3.0", "123456789012", client, out]
        )
        self.assertTrue((out / "c8g/PASS").exists())
        self.assertTrue((out / "t4g").exists())
        return result.returncode, (out / "PASS").exists()

    def test_reuses_candidate(self):
        self.assertEqual(self.run_release(), (0, True))

    def test_requires_both_sizes(self):
        self.assertEqual(self.run_release(fail_second=True), (1, False))
