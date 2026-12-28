"""Compare embedded BreakTest writers with four workers and concurrent chart reads."""

import argparse
import json
import os
from pathlib import Path
from statistics import median
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rounds", type=int, default=12)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--previous-compact", action="store_true",
                        help="expect a 0.5.0 baseline and also test it with v2 columns")
    parser.add_argument("--defaults-only", action="store_true", help="skip layout and lane controls")
    args = parser.parse_args()
    if args.rounds < 1 or args.previous.samefile(args.candidate):
        parser.error("supply two different builds and a positive round count")
    cases = [
        ("previous", args.previous, "auto", False),
        ("candidate", args.candidate, "auto", False),
        *((f"lanes-{n}", args.candidate, str(n), False) for n in (1, 2, 4)),
    ]
    if args.previous_compact:
        cases.insert(2, ("previous-v2", args.previous, "auto", True))
    if args.defaults_only:
        cases = cases[:2]
    samples = {name: [] for name, *_ in cases}
    base = {k: v for k, v in os.environ.items() if not k.startswith(("BT_DB_", "BREAKTEST_DB_"))}
    for i in range(args.rounds + 1):
        # Warm each build, then alternate the order of the two default builds.
        for name, binary, lanes, legacy in (cases if i % 2 else reversed(cases)):
            env = dict(base, BT_DB_WRITER_LANES=lanes)
            if legacy:
                env["BT_DB_COMPACT_REQUEST_COLUMNS"] = "0"
            result = json.loads(subprocess.check_output([binary.resolve()], env=env))
            version = 4 if args.previous_compact and name == "previous" else 2
            if result["format"] != f"breaktest-run-bundle-v{version}":
                raise ValueError(f"{name}: unexpected bundle format {result['format']}")
            if i:
                result["write_seal_ms"] = 1000 * result["rows"] / result["rows_s"] + result["seal_ms"]
                samples[name].append(result)
    if args.output:
        args.output.write_text(json.dumps(samples, indent=2) + "\n")
    keys = ["rows_s", "live_p95_ms", "seal_ms", "write_seal_ms", "read_ms", "bytes", "polls"]
    print(f"{'case':12}", *(f"{key:>13}" for key in keys))
    for name, trials in samples.items():
        print(f"{name:12}", *(f"{median(t[k] for t in trials):13.3f}" for k in keys))


if __name__ == "__main__":
    main()
