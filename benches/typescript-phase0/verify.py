#!/usr/bin/env python3
"""Verify the committed prototype and parity anchors; optionally restore source."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import subprocess
import tarfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--restore", type=Path, help="new directory; never an existing checkout")
    parser.add_argument("--archive", type=Path, help="optional external historical evidence archive")
    args = parser.parse_args()
    manifest = json.loads((HERE / "manifest.json").read_text())
    revision = manifest["prototypeRevision"]
    for name, expected in manifest["prototypeFiles"].items():
        source = subprocess.check_output(["git", "show", f"{revision}:{name}"], cwd=ROOT)
        assert digest(source) == expected, name
    if args.archive:
        expected = manifest["legacyExternalArtifacts"]["prototype-and-evidence.tar.gz"]
        assert digest(args.archive.read_bytes()) == expected, "archive digest"
        with tarfile.open(args.archive, "r:gz") as archive:
            members = archive.getmembers()
            assert {m.name for m in members} == set(manifest["legacyArchiveFiles"])
            for member in members:
                assert member.isfile() and not Path(member.name).is_absolute()
                assert ".." not in Path(member.name).parts
                assert digest(archive.extractfile(member).read()) == manifest["legacyArchiveFiles"][member.name]
    if args.restore:
        destination = args.restore.resolve()
        destination.mkdir(parents=True, exist_ok=False)
        source = subprocess.check_output(["git", "archive", revision], cwd=ROOT)
        with tarfile.open(fileobj=io.BytesIO(source)) as archive:
            archive.extractall(destination, filter="data")
        for name, expected in manifest["prototypeFiles"].items():
            assert digest((destination / name).read_bytes()) == expected, name
        print(f"Restored committed prototype {revision} to {destination}.")
    cases = json.loads((HERE / "parity-cases.json").read_text())
    for case in cases["cases"]:
        source = ROOT / "crates/bt-engine/tests" / (case["suite"] + ".rs")
        assert "fn " + case["test"] + "(" in source.read_text(), case["id"]
    print(f"Verified {len(manifest['prototypeFiles'])} committed prototype files and {len(cases['cases'])} parity anchors; historical binary provenance remains unverified.")


if __name__ == "__main__":
    main()
