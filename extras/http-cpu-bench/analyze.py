#!/usr/bin/env python3
"""Analyze collapsed JFR stacks: inclusive/exclusive frame costs, idle split, cluster sums.

Usage: analyze.py <collapsed-file> [--leaf=RE] [--incl=RE]
"""
import argparse
import re
from collections import Counter


def load(path):
    stacks = []
    with open(path) as f:
        for line in f:
            line = line.rstrip("\n")
            if not line:
                continue
            idx = line.rfind(" ")
            frames = line[:idx].split(";")
            count = int(line[idx + 1:])
            stacks.append((frames, count))
    return stacks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path")
    parser.add_argument("--incl", "--incl-pattern", action="append", default=[])
    parser.add_argument("--leaf", "--leaf-pattern", action="append", default=[])
    args = parser.parse_args()
    stacks = load(args.path)
    total = sum(c for _, c in stacks)
    stacks = [(frames, count) for frames, count in stacks
              if not any("cvwait" in frame or "kevent" in frame for frame in frames)]
    busy = sum(count for _, count in stacks)
    idle = total - busy
    share = idle / total if total else 0
    print(f"total={total} busy={busy} idle(cvwait+kevent)={idle} ({share:.1%})")
    if not busy:
        return

    # exclusive (leaf) counts
    leaf = Counter()
    for frames, c in stacks:
        leaf[frames[-1]] += c
    print("\n== Top 25 exclusive (leaf) frames ==")
    for frame, c in leaf.most_common(25):
        print(f"{c:6d} {c/busy:6.1%}busy {frame}")

    # inclusive for interesting clusters
    clusters = {
        "FunctionProperty/CompoundVariable/Property2": re.compile(r"FunctionProperty|CompoundVariable|Property2"),
        "recoverRunningVersion chain": re.compile(r"recoverRunningVersion|recoverOverlay|emptyTemporary"),
        "configureWithConfigElements": re.compile(r"configureWithConfigElements|configureSampler"),
        "SharedPropertyMap.get": re.compile(r"SharedPropertyMap"),
        "property reads (getPropertyOrNull/getString)": re.compile(r"getPropertyOrNull|getPropertyAsString|getStringValue|\.get\b"),
        "executeSamplePackage": re.compile(r"executeSamplePackage"),
        "HTTPHC5Impl": re.compile(r"HTTPHC5Impl"),
        "RegexExtractor": re.compile(r"RegexExtractor"),
        "TestCompiler": re.compile(r"TestCompiler"),
        "socket read (native)": re.compile(r"socketRead|SocketInputStream"),
    }

    def inclusive(pattern):
        return sum(count for frames, count in stacks if any(pattern.search(f) for f in frames))

    print("\n== Cluster inclusive (share of busy) ==")
    for name, pat in clusters.items():
        c = inclusive(pat)
        print(f"{c:6d} {c/busy:6.1%}busy  {name}")

    for pattern in args.incl:
        count = inclusive(re.compile(pattern))
        print(f"\n== inclusive {pattern} ==")
        print(f"{count:6d} {count/busy:6.1%}busy  MATCH")
    for pattern in args.leaf:
        pat = re.compile(pattern)
        print(f"\n== exclusive leaf matching {pattern} ==")
        matches = [(frame, count) for frame, count in leaf.most_common() if pat.search(frame)]
        for frame, count in matches[:30]:
            print(f"{count:6d} {count/busy:6.1%}busy  {frame}")


if __name__ == "__main__":
    main()
