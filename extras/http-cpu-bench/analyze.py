#!/usr/bin/env python3
"""Analyze collapsed JFR stacks: inclusive/exclusive frame costs, idle split, cluster sums.

Usage: analyze.py <collapsed-file> [--leaf-pattern RE] [--incl-pattern RE]
"""
import re
import sys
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
    path = sys.argv[1]
    stacks = load(path)
    total = sum(c for _, c in stacks)
    # idle split
    idle = sum(c for frames, c in stacks
               if "cvwait" in " ".join(frames) or "kevent" in " ".join(frames))
    busy = total - idle
    print(f"total={total} busy={busy} idle(cvwait+kevent)={idle} ({idle/total:.1%})")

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
    print("\n== Cluster inclusive (share of busy) ==")
    for name, pat in clusters.items():
        c = sum(c for frames, cnt in stacks for c in [cnt] if any(pat.search(f) for f in frames))
        print(f"{c:6d} {c/busy:6.1%}busy  {name}")

    # inclusive for a custom pattern
    for arg in sys.argv[2:]:
        if arg.startswith("--incl="):
            pat = re.compile(arg[7:])
            rows = Counter()
            for frames, cnt in stacks:
                if any(pat.search(f) for f in frames):
                    rows["MATCH"] += cnt
            print(f"\n== inclusive {arg[7:]} ==")
            for k, v in rows.items():
                print(f"{v:6d} {v/busy:6.1%}busy  {k}")
        elif arg.startswith("--leaf="):
            pat = re.compile(arg[7:])
            rows = Counter()
            for frames, cnt in stacks:
                if pat.search(frames[-1]):
                    rows[frames[-1]] += cnt
            print(f"\n== exclusive leaf matching {arg[7:]} ==")
            for k, v in rows.most_common(30):
                print(f"{v:6d} {v/busy:6.1%}busy  {k}")

if __name__ == "__main__":
    main()