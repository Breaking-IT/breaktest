"""Compare two bench_chart binaries in alternating order on macOS or Linux."""

import argparse
import json
import os
from pathlib import Path
from statistics import median
import subprocess
import sys
import tempfile


def measure(binary, store, seconds, width):
    # wait4 reports the peak for this child only. Include digest construction
    # in process memory, but use the example's own chart-only timer.
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen([binary.resolve(), store, seconds, width], stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
            if child.returncode:
                raise subprocess.CalledProcessError(child.returncode, child.args)
        output.seek(0)
        _, _, ms, digest = output.read().decode().split()
    rss = usage.ru_maxrss / (1024**2 if sys.platform == "darwin" else 1024)
    return dict(ms=float(ms), peak_mib=rss, digest=digest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("store", type=Path)
    parser.add_argument("seconds")
    parser.add_argument("width")
    parser.add_argument("--rounds", type=int, default=12)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.rounds < 1 or args.previous.samefile(args.candidate):
        parser.error("supply two different builds and a positive round count")
    binaries = {"previous": args.previous, "candidate": args.candidate}
    samples = {key: [] for key in binaries}
    reference = None
    for i in range(args.rounds + 1):
        for name in (binaries if i % 2 else reversed(binaries)):
            result = measure(binaries[name], args.store, args.seconds, args.width)
            if reference is None:
                reference = result["digest"]
            if result["digest"] != reference:
                raise ValueError(f"{name} returned a different chart in round {i}")
            if i:
                samples[name].append(result)
    if args.output:
        args.output.write_text(json.dumps(samples, indent=2) + "\n")
    for metric in ("ms", "peak_mib"):
        before, after = (median(r[metric] for r in trials) for trials in samples.values())
        print(f"{metric}: {before:.3f} -> {after:.3f} ({100 * (after / before - 1):+.1f}%)")


if __name__ == "__main__":
    main()
