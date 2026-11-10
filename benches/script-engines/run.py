#!/usr/bin/env python3
"""Runs the script-engine benchmark matrix and writes results/<timestamp>/.

    cargo build --release          (from the repository root)
    benches/script-engines/run.py              full matrix, about half an hour
    benches/script-engines/run.py --quick      short windows, a few minutes
    benches/script-engines/run.py --summarize results/<timestamp>

Every run is one process, so memory and CPU belong to one engine. Each process prints one
JSON line; they are collected in results.jsonl and results.csv, and summary.md holds the
tables.
"""

import argparse
import csv
import glob
import json
import os
import platform
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
BIN = os.path.join(ROOT, "target", "release")

# label -> (binary, variant, scripts it can run, isolation models)
JS = ["iban", "iban-bigint", "glue"]
LUA = ["iban", "glue"]
ENGINES = {
    "rust": ("bench-native", "", LUA, ["c"]),
    "quickjs": ("bench-quickjs", "", JS, ["a", "b", "c"]),
    "luau-jit": ("bench-luau", "jit", LUA, ["a", "b", "c"]),
    "luau": ("bench-luau", "nojit", LUA, ["a", "b", "c"]),
    "v8": ("bench-v8", "", JS, ["a", "b", "c"]),
    "v8-jitless": ("bench-v8", "jitless", JS, ["a", "b", "c"]),
    "groovy": ("groovy", "", LUA, ["jvm"]),
}


def groovy_command():
    jars = os.environ.get("GROOVY_JARS")
    if not jars:
        base = os.path.expanduser("~/.gradle/caches/modules-2/files-2.1/org.apache.groovy")
        found = []
        for name in ("groovy", "groovy-json"):
            hits = sorted(glob.glob(os.path.join(base, name, "6.*", "*", name + "-6.*.jar")))
            hits = [h for h in hits if "sources" not in h]
            if not hits:
                return None
            found.append(hits[-1])
        jars = os.pathsep.join(found)
    classes = os.path.join(ROOT, "target", "groovy")
    os.makedirs(classes, exist_ok=True)
    subprocess.run(["javac", "-cp", jars, "-d", classes, os.path.join(HERE, "groovy", "GroovyBench.java")], check=True)
    return ["java", "-cp", classes + os.pathsep + jars, "GroovyBench", "--scripts", os.path.join(HERE, "scripts")]


def command(label, groovy):
    binary, variant, _, _ = ENGINES[label]
    if binary == "groovy":
        return list(groovy)
    cmd = [os.path.join(BIN, binary)]
    if variant:
        cmd += ["--variant", variant]
    return cmd


def run_one(label, groovy, args, log, timeout=600):
    cmd = command(label, groovy) + [str(a) for a in args]
    env = dict(os.environ, BENCH_T0_NS=str(time.time_ns()))
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=timeout)
    except subprocess.TimeoutExpired:
        log.write("TIMEOUT %s %s\n" % (label, " ".join(map(str, args))))
        return None
    line = proc.stdout.strip().splitlines()[-1] if proc.stdout.strip() else ""
    if proc.returncode != 0 or not line.startswith("{"):
        log.write("FAILED %s %s rc=%s\n%s\n%s\n" % (label, " ".join(map(str, args)), proc.returncode, proc.stdout[-2000:], proc.stderr[-2000:]))
        return None
    row = json.loads(line)
    row["label"] = label
    return row


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--quick", action="store_true")
    ap.add_argument("--engines", default=",".join(ENGINES))
    ap.add_argument("--modes", default="check,startup,memory,throughput,fixed")
    ap.add_argument("--users", default="1000,5000")
    ap.add_argument("--threads", type=int, default=4, help="worker threads for memory and fixed load")
    ap.add_argument("--max-threads", type=int, default=8, help="threads for the all-cores throughput run")
    ap.add_argument("--isolations", default="a,b,c,jvm")
    ap.add_argument("--scripts", default="iban,iban-bigint,glue")
    ap.add_argument("--summarize")
    opts = ap.parse_args()
    if opts.summarize:
        rows = [json.loads(l) for l in open(os.path.join(opts.summarize, "results.jsonl"))]
        print(summarize(rows))
        return

    keep_iso = opts.isolations.split(",")
    keep_scripts = opts.scripts.split(",")
    for label, (binary, variant, scripts, isolations) in list(ENGINES.items()):
        ENGINES[label] = (binary, variant, [s for s in scripts if s in keep_scripts], [i for i in isolations if i in keep_iso])
    labels = [l for l in opts.engines.split(",") if l in ENGINES and ENGINES[l][2] and ENGINES[l][3]]
    modes = opts.modes.split(",")
    users = [int(u) for u in opts.users.split(",")]
    groovy = groovy_command() if "groovy" in labels else None
    if "groovy" in labels and groovy is None:
        print("Groovy 6 jars not found (set GROOVY_JARS); skipping groovy", file=sys.stderr)
        labels.remove("groovy")

    out = os.path.join(HERE, "results", time.strftime("%Y%m%d-%H%M%S"))
    os.makedirs(out)
    with open(os.path.join(out, "env.txt"), "w") as env:
        env.write("platform: %s\nmachine: %s\ncpus: %s\n" % (platform.platform(), platform.machine(), os.cpu_count()))
        for cmd in (["rustc", "--version"], ["java", "-version"], ["sysctl", "-n", "machdep.cpu.brand_string"]):
            try:
                p = subprocess.run(cmd, capture_output=True, text=True)
                env.write((p.stdout + p.stderr).strip() + "\n")
            except OSError:
                pass
        env.write("options: %s\n" % vars(opts))
        for label in labels:
            binary = ENGINES[label][0]
            path = os.path.join(BIN, binary)
            if os.path.exists(path):
                env.write("binary_bytes %s %d\n" % (binary, os.path.getsize(path)))

    rows = []
    log = open(os.path.join(out, "failures.log"), "w")
    results = open(os.path.join(out, "results.jsonl"), "w")

    def record(row):
        if row is not None:
            rows.append(row)
            results.write(json.dumps(row) + "\n")
            results.flush()

    def note(text):
        print(time.strftime("%H:%M:%S"), text, flush=True)

    warm_tp, dur_tp = (1, 2) if opts.quick else (3, 5)
    warm_fx, dur_fx = (2, 5) if opts.quick else (10, 20)

    if "check" in modes:
        note("check")
        for label in labels:
            _, _, scripts, isolations = ENGINES[label]
            for script in scripts:
                for iso in isolations:
                    row = run_one(label, groovy, ["--mode", "check", "--script", script, "--isolation", iso], log)
                    if row is None:
                        note("CHECK FAILED %s %s %s" % (label, script, iso))
                    record(row)

    if "startup" in modes:
        note("startup")
        for label in labels:
            iso = "c" if "c" in ENGINES[label][3] else ENGINES[label][3][0]
            samples = [run_one(label, groovy, ["--mode", "startup", "--script", "iban", "--isolation", iso], log) for _ in range(5 if opts.quick else 15)]
            samples = [s for s in samples if s]
            if samples:
                row = dict(samples[0])
                for key in ("init_us", "first_exec_us", "second_exec_us", "main_to_first_result_us", "spawn_to_first_result_us", "rss_bytes"):
                    row[key] = statistics.median(s[key] for s in samples)
                row["runs"] = len(samples)
                record(row)

    if "memory" in modes:
        note("memory")
        for label in labels:
            _, _, scripts, isolations = ENGINES[label]
            for n in users:
                for script in [s for s in ("iban", "glue") if s in scripts]:
                    for iso in isolations:
                        if script == "glue" and iso == "a":
                            continue
                        record(run_one(label, groovy, ["--mode", "memory", "--script", script, "--isolation", iso, "--users", n, "--threads", opts.threads], log))

    if "throughput" in modes:
        note("throughput")
        for label in labels:
            _, _, scripts, isolations = ENGINES[label]
            for script in scripts:
                for iso in [i for i in isolations if i != "a"]:
                    for threads in (1, opts.max_threads):
                        record(run_one(label, groovy, ["--mode", "throughput", "--script", script, "--isolation", iso, "--users", 1000, "--threads", threads, "--warmup", warm_tp, "--duration", dur_tp], log))

    if "fixed" in modes:
        note("fixed load")
        for label in labels:
            _, _, scripts, isolations = ENGINES[label]
            for n in users:
                for script in [s for s in ("iban", "glue") if s in scripts]:
                    for iso in [i for i in isolations if i != "a"]:
                        record(run_one(label, groovy, ["--mode", "fixed", "--script", script, "--isolation", iso, "--users", n, "--threads", opts.threads, "--warmup", warm_fx, "--duration", dur_fx], log))

    results.close()
    log.close()
    keys = []
    for row in rows:
        for key in row:
            if key not in keys:
                keys.append(key)
    with open(os.path.join(out, "results.csv"), "w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=keys)
        writer.writeheader()
        writer.writerows(rows)
    with open(os.path.join(out, "summary.md"), "w") as f:
        f.write(summarize(rows))
    note("done: " + out)


# ----------------------------------------------------------------------------------------------


def fmt_bytes(n):
    if n >= 1 << 30:
        return "%.2f GB" % (n / (1 << 30))
    if n >= 1 << 20:
        return "%.1f MB" % (n / (1 << 20))
    if n >= 1 << 10:
        return "%.1f KB" % (n / (1 << 10))
    return "%d B" % n


def fmt_us(us):
    if us >= 1000:
        return "%.1f ms" % (us / 1000)
    if us >= 10:
        return "%.0f µs" % us
    return "%.2f µs" % us


def table(header, lines):
    out = ["| " + " | ".join(header) + " |", "|" + "|".join("---" if i == 0 else "---:" for i in range(len(header))) + "|"]
    out += ["| " + " | ".join(str(c) for c in line) + " |" for line in lines]
    return "\n".join(out) + "\n"


def summarize(rows):
    order = list(ENGINES)
    by = lambda mode: [r for r in rows if r["mode"] == mode]
    pick = lambda mode, **kw: {r["label"]: r for r in by(mode) if all(r.get(k) == v for k, v in kw.items())}
    out = []

    out.append("## Startup (one VM, one user; median)\n")
    lines = []
    for label in order:
        r = pick("startup").get(label)
        if r:
            lines.append([label, fmt_us(r.get("spawn_to_first_result_us", 0)), fmt_us(r["init_us"]), fmt_us(r["first_exec_us"]), fmt_us(r["second_exec_us"]), fmt_bytes(r["rss_bytes"])])
    out.append(table(["engine", "process start → first result", "engine init + compile", "first run", "second run", "RSS"], lines))

    for script in ("iban", "glue"):
        isolations = ["a", "b", "c"] if script == "iban" else ["b", "c"]
        for n in sorted({r["users"] for r in by("memory")}):
            out.append("## Memory, %d users, script `%s` (4 worker threads)\n" % (n, script))
            lines = []
            for label in order:
                for iso in isolations + ["jvm"]:
                    r = pick("memory", users=n, script=script, isolation=iso).get(label)
                    if r:
                        lines.append([label, iso, fmt_bytes(r["rss_created_bytes"]), fmt_bytes(r["rss_steady_bytes"]), fmt_bytes(r["peak_rss_bytes"]), fmt_bytes(max(r["rss_steady_bytes"] - r["rss_before_bytes"], 0) / n), fmt_us(r["create_us_per_user"])])
            out.append(table(["engine", "isolation", "RSS after first run", "RSS after 20 more", "peak RSS", "per user", "create per user"], lines))

    for script in ("iban", "iban-bigint", "glue"):
        out.append("## Throughput, script `%s`\n" % script)
        lines = []
        for label in order:
            for iso in ("b", "c", "jvm"):
                one = [r for r in by("throughput") if r["label"] == label and r["script"] == script and r["isolation"] == iso and r["threads"] == 1]
                many = [r for r in by("throughput") if r["label"] == label and r["script"] == script and r["isolation"] == iso and r["threads"] > 1]
                if one:
                    r = one[0]
                    m = many[0] if many else None
                    lines.append([label, iso, "%.0f" % r["execs_per_s"], fmt_us(r["ns_per_exec"] / 1000), fmt_us(r["p50_ns"] / 1000), fmt_us(r["p99_ns"] / 1000), "%.0f" % m["execs_per_s"] if m else "", fmt_us(m["cpu_us_per_exec"]) if m else ""])
        threads = max([r["threads"] for r in by("throughput")] or [0])
        out.append(table(["engine", "isolation", "runs/s, 1 thread", "time per run", "p50", "p99", "runs/s, %d threads" % threads, "CPU per run, %d threads" % threads], lines))

    for script in ("iban", "glue"):
        for n in sorted({r["users"] for r in by("fixed")}):
            out.append("## Fixed load: %d users, each runs `%s` once per second\n" % (n, script))
            lines = []
            for label in order:
                for iso in ("b", "c", "jvm"):
                    r = pick("fixed", users=n, script=script, isolation=iso).get(label)
                    if r:
                        lines.append([label, iso, "%.0f" % r["execs_per_s"], fmt_us(r["cpu_us_per_exec"]), "%.1f%%" % (r["cpu_cores"] * 100), fmt_bytes(r["rss_bytes"]), int(r["late_ticks"])])
            out.append(table(["engine", "isolation", "runs/s", "CPU per run", "CPU (of one core)", "RSS", "late ticks"], lines))
    return "\n".join(out)


if __name__ == "__main__":
    main()
