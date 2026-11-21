"""Run with python3 -m unittest discover -s benches/vu-capacity (Python 3.9 or later)."""
from contextlib import nullcontext, redirect_stdout
import io
import json
import os
from pathlib import Path
import platform
import plistlib
import sys
import tempfile
import unittest
from unittest.mock import patch

import compare
import run


class MacHostIdTests(unittest.TestCase):
    def test_missing_identity_allows_fresh_checkpoint_but_rejects_resume(self):
        samples = {
            "truncated XML": b'<?xml version="1.0"?><plist><array>',
            "wrong root": plistlib.dumps("unexpected"),
            "wrong UUID type": plistlib.dumps([{"IOPlatformUUID": 42}]),
        }
        with (tempfile.TemporaryDirectory() as tmp, patch.object(sys, "platform", "darwin"),
              patch.object(platform, "platform", return_value="macOS")):
            out = Path(tmp) / "results.json"
            for name, data in samples.items():
                with self.subTest(name=name), patch.object(run.subprocess, "check_output", return_value=data):
                    fresh = run.checkpoint(out, False, "k6")
                    self.assertIsNone(fresh["hostId"])
                    run.reporter(fresh, "loaded", out)({2: 1024}, {}, [])
                    saved = out.read_bytes()
                    with self.assertRaisesRegex(SystemExit, "hostId"):
                        run.checkpoint(out, True, "k6")
                    self.assertEqual(out.read_bytes(), saved)

    def test_valid_mac_identity_is_stable(self):
        data = plistlib.dumps([{"IOPlatformUUID": "00112233-4455-6677-8899-aabbccddeeff"}])
        with patch.object(sys, "platform", "darwin"), patch.object(run.subprocess, "check_output", return_value=data):
            digest = run.host_id()
            self.assertRegex(digest, r"^[0-9a-f]{64}$")
            self.assertEqual(run.host_id(), digest)


class CapacityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name) / "results.json"
        # `enterContext` needs Python 3.11; the system Python of macOS is older.
        for manager in (patch.object(run, "peer", return_value=nullcontext([])),
                        patch.object(run, "host_id", return_value="host-a"),
                        redirect_stdout(io.StringIO())):
            manager.__enter__()
            self.addCleanup(manager.__exit__, None, None, None)
        self.host = {"hostId": "host-a", "platform": platform.platform(), "logicalCPUs": os.cpu_count()}

    def test_resume_preserves_other_profiles_and_exclusions(self):
        old_failure = {"users": 32, "attempt": 1, "reason": "earlier timeout"}
        idle = {"peakBytes": {"32": 400}, "budgets": {}, "excludedTrials": []}
        data = {"tool": "k6", "toolVersion": "k6 v1", **self.host, "profiles": {"idle": idle, "loaded": {
            "peakBytes": {"32": 320}, "excludedTrials": [old_failure]}}}
        self.out.write_text(json.dumps(data))
        calls = []

        def measure(tool, folder, users, profile, urls):
            calls.append(users)
            if len(calls) == 1:
                raise RuntimeError("new timeout")
            return users * 10

        with (patch.object(sys, "argv", ["compare.py", "--tool", "k6", "--resume", "--out",
                                         str(self.out), "--profiles", "loaded"]),
              patch.object(compare, "tool_version", return_value="k6 v1"),
              patch.object(compare, "measure", measure), patch.object(compare.subprocess, "run"),
              patch.object(compare, "descriptor_limit", return_value=256 + 6 * 64)):
            compare.main()
        saved = json.loads(self.out.read_text())["profiles"]
        self.assertEqual(saved["idle"], idle)
        self.assertEqual(saved["loaded"]["peakBytes"], {"32": 320, "64": 640})
        self.assertEqual(saved["loaded"]["excludedTrials"], [
            old_failure, {"users": 64, "attempt": 1, "reason": "new timeout"}])
        self.assertEqual(calls, [64, 64])

    def test_interrupted_write_preserves_last_checkpoint(self):
        self.out.write_text('{"previous": true}')
        def interrupt(data, stream, **kwargs):
            stream.write("{")
            raise KeyboardInterrupt()
        with patch.object(json, "dump", interrupt), self.assertRaises(KeyboardInterrupt):
            run.reporter({"profiles": {}}, "loaded", self.out)({}, {}, [])
        self.assertEqual(json.loads(self.out.read_text()), {"previous": True})
        self.assertEqual(list(self.out.parent.iterdir()), [self.out])

    def test_compare_rejects_another_tool_before_writing(self):
        original = '{"tool":"k6","profiles":{}}'
        self.out.write_text(original)
        with (patch.object(sys, "argv", ["compare.py", "--resume", "--tool", "gatling",
                                         "--out", str(self.out)]),
              self.assertRaisesRegex(SystemExit, "tool")):
            compare.main()
        self.assertEqual(self.out.read_text(), original)

    def test_breaktest_resume_checks_binary_contents(self):
        binary = self.out.parent / "bt"
        binary.write_bytes(b"first")
        saved = run.checkpoint(self.out, False, "breaktest", binary)
        self.out.write_text(json.dumps(saved))
        self.assertEqual(run.checkpoint(self.out, True, "breaktest", binary), saved)
        binary.write_bytes(b"other")
        original = self.out.read_bytes()
        with (patch.object(sys, "argv", ["run.py", "--resume", "--bt", str(binary),
                                         "--out", str(self.out)]),
              self.assertRaisesRegex(SystemExit, "binarySha256")):
            run.main()
        self.assertEqual(self.out.read_bytes(), original)
        del saved["binarySha256"]
        self.out.write_text(json.dumps(saved))
        with self.assertRaisesRegex(SystemExit, "binarySha256"):
            run.checkpoint(self.out, True, "breaktest", binary)

    def test_bisects_crossing_before_ceiling_and_resumes_lower_bound(self):
        calls = []
        def measure(tool, folder, users, profile, urls):
            calls.append(users)
            return users * 6_000_000
        first = run.search(None, None, "loaded", measure, max_loaded=100)
        self.assertEqual(max(calls), 100)
        low, high = first["budgets"][500_000_000].values()
        self.assertLessEqual(low, 83)
        self.assertGreaterEqual(high, 84)
        self.assertLessEqual(high - low, max(1, low // 20))
        self.assertEqual(first["budgets"][1_000_000_000],
                         {"fitVUs": 100, "overBudgetVUs": None})
        calls.clear()
        second = run.search(None, None, "loaded", measure, max_loaded=180, known=first)
        self.assertGreater(min(calls), 100)
        self.assertLessEqual(max(calls), 180)
        self.assertIsNotNone(second["budgets"][1_000_000_000]["overBudgetVUs"])

    def test_resume_refines_bracket_after_temporary_descriptor_limit(self):
        def measure(tool, folder, users, profile, urls):
            return users * 6_000_000

        partial = {"peakBytes": {"64": 384_000_000, "128": 768_000_000}}
        limited = run.search(None, None, "loaded", measure, known=partial, max_loaded=70)
        self.assertEqual(limited["budgets"][500_000_000],
                         {"fitVUs": 70, "overBudgetVUs": 128})
        resumed = run.search(None, None, "loaded", measure, known=limited, max_loaded=200)
        edge = resumed["budgets"][500_000_000]
        self.assertLessEqual(edge["fitVUs"], 83)
        self.assertGreaterEqual(edge["overBudgetVUs"], 84)
        self.assertLessEqual(edge["overBudgetVUs"] - edge["fitVUs"], edge["fitVUs"] // 20)

    def test_ceiling_below_initial_probe(self):
        for ceiling in (0, 7):
            with self.subTest(ceiling=ceiling):
                result = run.search(None, None, "loaded", lambda *args: 1, max_loaded=ceiling)
                self.assertEqual(list(result["peakBytes"]), [ceiling] if ceiling else [])
                for edge in result["budgets"].values():
                    self.assertEqual(edge, {"fitVUs": ceiling, "overBudgetVUs": None})


    def test_resume_rejects_another_host_or_tool_version(self):
        saved = {"tool": "k6", "toolVersion": "k6 v0", **self.host, "profiles": {}}
        self.out.write_text(json.dumps(saved))
        argv = ["compare.py", "--resume", "--tool", "k6", "--out", str(self.out), "--profiles", "idle"]
        with (patch.object(sys, "argv", argv), patch.object(compare.subprocess, "run"),
              patch.object(compare, "tool_version", return_value="k6 v1"),
              self.assertRaisesRegex(SystemExit, "toolVersion")):
            compare.main()
        saved.update(toolVersion="k6 v1", logicalCPUs=self.host["logicalCPUs"] + 1)
        self.out.write_text(json.dumps(saved))
        with self.assertRaisesRegex(SystemExit, "logicalCPUs"):
            run.checkpoint(self.out, True, "k6")
        self.assertEqual(json.loads(self.out.read_text()), saved)

    def test_resume_requires_same_machine_even_with_matching_platform_and_cpu_count(self):
        saved = run.checkpoint(self.out, False, "k6")
        self.out.write_text(json.dumps(saved))
        with patch.object(run, "host_id", return_value="host-b"), self.assertRaisesRegex(SystemExit, "hostId"):
            run.checkpoint(self.out, True, "k6")
        self.assertEqual(json.loads(self.out.read_text()), saved)

    def test_gatling_version_probe_uses_trial_environment_and_parses_version_line(self):
        folder = self.out.parent
        (folder / "classpath").write_text("/lib/gatling-app-3.14.3.jar")
        options = dict.fromkeys(("JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"), "-Xmx128m")
        with patch.dict(os.environ, options), patch.object(compare.subprocess, "run") as probe:
            probe.return_value.stderr = 'launcher warning\nopenjdk version "27" 2026-09-15\n'
            version = compare.tool_version("gatling", folder)
            self.assertEqual(version, 'gatling 3.14.3, openjdk version "27" 2026-09-15')
            self.assertTrue(options.keys().isdisjoint(probe.call_args.kwargs["env"]))
            probe.return_value.stderr = 'launcher warning\nopenjdk version "28"\n'
            self.assertNotEqual(compare.tool_version("gatling", folder), version)

    def test_unidentified_gatling_build_cannot_resume(self):
        folder = self.out.parent
        (folder / "classpath").write_text("/lib/custom-bundle.jar")
        version = compare.tool_version("gatling", folder)
        saved = run.checkpoint(self.out, False, "gatling")
        run.identify(saved, self.out, False, toolVersion=version)
        with self.assertRaisesRegex(SystemExit, "toolVersion"):
            run.identify(saved, self.out, True, toolVersion=version)

    def test_checkpoint_keeps_the_mode_of_the_file_it_replaces(self):
        report = run.reporter({"profiles": {}}, "idle", self.out)
        umask = os.umask(0o027)
        try:
            report({}, {}, [])
        finally:
            os.umask(umask)
        self.assertEqual(self.out.stat().st_mode & 0o777, 0o640)
        self.out.chmod(0o604)
        report({}, {}, [])
        self.assertEqual(self.out.stat().st_mode & 0o777, 0o604)

if __name__ == "__main__":
    unittest.main()
