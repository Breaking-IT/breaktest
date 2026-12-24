"""Offline checks for AWS ordering, fail-closed validation and cleanup."""

from contextlib import ExitStack
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import build


class BuildTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.calls = []
        self.encrypted = False
        self.base_available = True

    def aws(self, service, op, *args):
        self.calls.append((op, *args))
        if op == "describe-images":
            if "self" in args:
                return {
                    "Images": [
                        {
                            "Architecture": "arm64",
                            "Name": "BreakTest-0.2.0-arm64-original",
                            "RootDeviceName": "/dev/sda1",
                            "Public": False,
                            "ImdsSupport": "v2.0",
                            "BlockDeviceMappings": [
                                {"VirtualName": "ephemeral0"},
                                {
                                    "Ebs": {
                                        "SnapshotId": "snap-1",
                                        "VolumeSize": 8,
                                        "Encrypted": self.encrypted,
                                    }
                                },
                            ],
                        }
                    ]
                }
            if not self.base_available:
                return {"Images": []}
            return {
                "Images": [
                    {
                        "CreationDate": "today",
                        "ImageId": build.BASELINE["base"],
                        "RootDeviceName": "/dev/sda1",
                    }
                ]
            }
        if op == "run-instances":
            image = args[args.index("--image-id") + 1]
            return {"Instances": [{"InstanceId": "i-" + image}]}
        return {
            "get-caller-identity": {"Account": "123"},
            "describe-vpcs": {"Vpcs": [{"VpcId": "default"}]},
            "create-security-group": {"GroupId": "sg-owned"},
            "create-key-pair": {"KeyMaterial": "secret"},
            "describe-instances": {
                "Reservations": [
                    {
                        "Instances": [
                            {
                                "BlockDeviceMappings": [{"Ebs": {"VolumeId": "vol"}}],
                                "PublicIpAddress": "192.0.2.1",
                            }
                        ]
                    }
                ]
            },
            "create-image": {"ImageId": "candidate"},
        }.get(op, {})

    def simulate(self, account="123", **options):
        def download(version, archive):
            archive.touch()
            return "digest"

        with ExitStack() as stack:
            stack.enter_context(patch.object(build, "aws", self.aws))
            stack.enter_context(patch.object(build, "download", download))
            stack.enter_context(
                patch.object(
                    build,
                    "wait_ssh",
                    side_effect=["builder", "updated", "first", "second"],
                )
            )
            stack.enter_context(patch.object(build.subprocess, "run"))
            url = stack.enter_context(patch.object(build.urllib.request, "urlopen"))
            url.return_value.__enter__.return_value.read.return_value = b"192.0.2.2"
            build.build("0.2.0", account, self.root, self.root, stack, **options)

    def test_build(self):
        self.simulate()
        ledger = json.loads((self.root / "ledger.json").read_text())
        self.assertEqual(ledger["reboot"], "second")
        lookup = next(call for call in self.calls if call[0] == "describe-images")
        self.assertIn("099720109477", lookup)
        self.assertTrue(
            any("ubuntu-resolute-26.04-arm64-minimal-" in arg for arg in lookup)
        )
        self.assertNotEqual(ledger["builder_key"], ledger["tester_key"])
        events = [c[0] for c in self.calls]
        self.assertLess(events.index("stop-instances"), events.index("create-image"))
        self.assertEqual(events.count("terminate-instances"), 2)
        self.assertEqual(events.count("delete-key-pair"), 2)
        self.assertEqual(
            self.calls[-1], ("delete-security-group", "--group-id", "sg-owned")
        )

    def test_retest(self):
        ledger = self.root / "source.json"
        ledger.write_text(
            json.dumps(
                dict(
                    version="0.2.0",
                    region="us-east-1",
                    ami="candidate",
                    run="original",
                    base="base",
                    sha256="digest",
                )
            )
        )
        with patch.object(build, "browser_test") as browser:
            self.simulate(candidate=ledger, size="t4g.medium", client=Path("bt"))
        self.assertEqual(browser.call_count, 2)
        events = [c[0] for c in self.calls]
        self.assertNotIn("create-image", events)
        self.assertEqual(events.count("run-instances"), 1)
        self.assertIn("t4g.medium", self.calls[events.index("run-instances")])

    def test_missing_pinned_image(self):
        self.base_available = False
        with self.assertRaisesRegex(RuntimeError, "pinned Canonical"):
            self.simulate()
        self.assertNotIn("run-instances", [c[0] for c in self.calls])

    def test_wrong_account(self):
        with self.assertRaises(ValueError):
            self.simulate("456")
        self.assertEqual(self.calls, [("get-caller-identity",)])

    def test_cleanup_on_rejected_snapshot(self):
        self.encrypted = True
        with self.assertRaisesRegex(RuntimeError, "unencrypted"):
            self.simulate()
        self.assertIn(
            ("terminate-instances", "--instance-ids", "i-" + build.BASELINE["base"]),
            self.calls,
        )
        self.assertEqual(self.calls[-1][0], "delete-security-group")
        self.assertNotIn("reboot-instances", [c[0] for c in self.calls])
