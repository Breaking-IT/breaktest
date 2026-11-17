#!/usr/bin/env python3
"""Benchmark rig: start-up, CPU per request and memory per user of `bt`, per protocol.

    cargo build --release -p bt-cli && cargo build --release -p bt-engine --example bench_target
    python3 benches/rig/run.py --out /tmp/rig            # full run
    python3 benches/rig/run.py --out /tmp/rig --quick    # short run, small sizes
    python3 benches/rig/run.py --out /tmp/rig --check benches/rig/budgets.json

Everything runs on 127.0.0.1 against `bench_target`. With --k6, the CPU suite is repeated
with k6 (must be on PATH). On Linux, --target-cores and --client-cores pin both sides with
taskset. See README.md for what each number means.
"""
import argparse, json, os, pathlib, platform, resource, shutil, statistics, subprocess, sys, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
BT = ROOT / "target/release/bt"
TARGET = ROOT / "target/release/examples/bench_target"
HTTP_PORT, HTTPS_PORT = 18080, 18443
PROTOCOLS = {
    "http": (f"http://127.0.0.1:{HTTP_PORT}/", "1.1"),
    "https": (f"https://127.0.0.1:{HTTPS_PORT}/", "1.1"),
    "h2": (f"https://127.0.0.1:{HTTPS_PORT}/", "2"),
    "h3": (f"https://127.0.0.1:{HTTPS_PORT}/", "3"),
}
LINUX = platform.system() == "Linux"


def pinned(cores, command):
    return ["taskset", "-c", cores, *command] if cores and LINUX else command


def run_measured(command, cwd, env=None):
    """Like `measure`, but with this child's own resource usage (not all children so far)."""
    started = time.monotonic()
    process = subprocess.Popen(command, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    out = process.stdout.read()
    err = process.stderr.read()
    _, status, usage = os.wait4(process.pid, 0)
    process.returncode = os.waitstatus_to_exitcode(status)
    wall = time.monotonic() - started
    peak = usage.ru_maxrss / (1024 if LINUX else 1024 * 1024)
    return {"out": out.decode(), "err": err.decode(), "exit": process.returncode, "cpu_s": usage.ru_utime + usage.ru_stime, "rss_mb": peak, "wall_s": wall}


def plan(work, name, url, version, users, duration, pacing_ms, ramp_s=1, script=False, iterations=None):
    """Write the TypeScript project `work/name/` (breaktest.config.ts) and return its directory."""
    headers = ', headers: { "X-Iban": generateIban() }' if script else ""
    imports = 'import { generateIban } from "./iban";\n' if script else ""
    # A number of iterations ends the run by itself; otherwise the test's duration does.
    load = f"loops: {iterations}" if iterations else f'pacing: "{pacing_ms}ms"'
    total = "10m" if iterations else f"{duration}s"
    text = f"""import {{ flow, defineProject }} from "breaktest";
{imports}export const get = flow({{ name: "get" }}, async vu => {{
    await vu.get("{url}", {{ name: "GET"{headers} }});
}});
export default defineProject({{
    name: "rig",
    profiles: {{ rig: {{ http: {{ version: "{version}" }}, cookies: false }} }},
    tests: {{
        rig: {{ duration: "{total}", profile: "rig", flows: [{{ flow: get, stages: [{{ users: {users}, ramp: "{ramp_s}s" }}], {load} }}] }},
    }},
}});
"""
    path = work / name
    path.mkdir()
    (path / "breaktest.config.ts").write_text(text)
    if script:
        shutil.copy(ROOT / "benches/http/keepalive-script/iban.ts", path / "iban.ts")
    return path


def bt(args, work, plan_path, workers=None):
    command = [str(BT), "run", str(plan_path), "--test", "rig", "--insecure", "--quiet", "--events"]
    if workers:
        command += ["--workers", str(workers)]
    result = run_measured(pinned(args.client_cores, command), work)
    summary = None
    for line in result["out"].splitlines():
        if line.startswith('{"type":"summary"'):
            summary = json.loads(line)
    if summary is None:
        raise SystemExit(f"bt gave no summary for {plan_path}:\n{result['err'][-2000:]}")
    return result, summary


def k6(args, work, name, url, version, users, duration, rate):
    script = work / f"{name}.js"
    script.write_text(f"""import http from 'k6/http';
export const options = {{
  insecureSkipTLSVerify: true, discardResponseBodies: true, summaryTrendStats: ['avg'],
  scenarios: {{ rig: {{ executor: 'constant-arrival-rate', rate: {rate}, timeUnit: '1s', duration: '{duration}s', preAllocatedVUs: {users}, maxVUs: {users} }} }},
}};
export default function () {{ http.get('{url}'); }}
""")
    env = dict(os.environ, K6_NO_USAGE_REPORT="true")
    if version == "1.1":
        env["GODEBUG"] = "http2client=0"
    summary = work / f"{name}.k6.json"
    result = run_measured(pinned(args.client_cores, ["k6", "run", "--quiet", "--summary-export", str(summary), str(script)]), work, env)
    data = json.loads(summary.read_text())["metrics"]
    return result, {"requests": data["http_reqs"]["count"], "errors": round(data.get("http_req_failed", {}).get("passes", 0))}


def stats():
    with urllib.request.urlopen(f"http://127.0.0.1:{HTTP_PORT}/__stats", timeout=5) as response:
        return json.load(response)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=pathlib.Path, required=True, help="new directory for plans, raw output and results.json")
    parser.add_argument("--quick", action="store_true", help="short durations and small sizes, to see that it works")
    parser.add_argument("--suites", default="startup,cpu,memory")
    parser.add_argument("--protocols", default="http,https,h2,h3")
    parser.add_argument("--rates", help="requests/s for the CPU suite, comma separated")
    parser.add_argument("--users", help="user counts for the memory suite, comma separated")
    parser.add_argument("--k6", action="store_true", help="repeat the CPU suite with k6 (no HTTP/3)")
    parser.add_argument("--target-cores", help="Linux: cores for the target, e.g. 0-3")
    parser.add_argument("--client-cores", help="Linux: cores for the load generator, e.g. 4-7")
    parser.add_argument("--target-threads", type=int, default=4)
    parser.add_argument("--check", type=pathlib.Path, help="budgets file; exit 1 when a number is over its budget")
    args = parser.parse_args()

    for binary in (BT, TARGET):
        if not binary.exists():
            raise SystemExit(f"{binary} is missing; build it first (see the top of this file)")
    args.out.mkdir(parents=True, exist_ok=False)
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    wanted = 200_000 if hard == resource.RLIM_INFINITY else min(hard, 200_000)
    try:
        resource.setrlimit(resource.RLIMIT_NOFILE, (wanted, hard))
    except (ValueError, OSError):
        wanted = soft
    port_room = 60_000 if LINUX else 15_000  # local ports towards one address and port

    rates = [int(v) for v in args.rates.split(",")] if args.rates else ([1000, 5000] if args.quick else [1000, 10_000, 50_000])
    sizes = [int(v) for v in args.users.split(",")] if args.users else ([1000, 3000] if args.quick else [1000, 10_000, 50_000])
    sizes = [n for n in sizes if n <= min(port_room, wanted - 1000)] or [1000]
    cpu_seconds, memory_seconds = (6, 22) if args.quick else (20, 32)
    protocols = [p for p in args.protocols.split(",") if p in PROTOCOLS]
    suites = args.suites.split(",")

    target = subprocess.Popen(pinned(args.target_cores, [str(TARGET), "--threads", str(args.target_threads)]), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(0.7)
    results, rows = {}, []

    def record(key, value, unit, note=""):
        results[key] = value
        rows.append((key, value, unit, note))
        print(f"{key:44} {value:>12.2f} {unit:10} {note}", flush=True)

    try:
        if "startup" in suites:
            for protocol in protocols:
                url, version = PROTOCOLS[protocol]
                for label, script in (("plain", False), ("script", True)):
                    path = plan(args.out, f"startup-{protocol}-{label}", url, version, 1, 1, 0, script=script, iterations=1)
                    times, walls = [], []
                    for _ in range(3 if args.quick else 9):
                        result, summary = bt(args, args.out, path, workers=1)
                        times.append(summary["startupMs"])
                        walls.append(result["wall_s"] * 1000)
                    record(f"startup.{protocol}.{label}.first_byte_ms", statistics.median(times), "ms", "launch of main to first byte sent")
                    record(f"startup.{protocol}.{label}.process_ms", statistics.median(walls), "ms", "whole process, one request")

        if "cpu" in suites:
            for protocol in protocols:
                url, version = PROTOCOLS[protocol]
                for rate in rates:
                    users = max(rate // 10, 10)  # every user sends 10 requests a second
                    before = stats()["requests"]
                    path = plan(args.out, f"cpu-{protocol}-{rate}", url, version, users, cpu_seconds, 100)
                    result, summary = bt(args, args.out, path)
                    seen = stats()["requests"] - before
                    note = f"{summary['requests'] / summary['seconds']:.0f} req/s, {summary['errors']} errors, peak {result['rss_mb']:.0f} MB"
                    if abs(summary["requests"] - seen) > summary["requests"] * 0.01:
                        note += f", target counted {seen}"
                    record(f"cpu.{protocol}.{rate}.bt_us_per_request", result["cpu_s"] * 1e6 / max(summary["requests"], 1), "µs", note)
                    results[f"cpu.{protocol}.{rate}.bt_errors"] = summary["errors"]
                    results[f"cpu.{protocol}.{rate}.bt_achieved_rps"] = summary["requests"] / summary["seconds"]
                    if args.k6 and protocol != "h3":
                        result, counts = k6(args, args.out, f"cpu-{protocol}-{rate}", url, version, users, cpu_seconds, rate)
                        note = f"{counts['requests'] / cpu_seconds:.0f} req/s, {counts['errors']} errors, peak {result['rss_mb']:.0f} MB"
                        record(f"cpu.{protocol}.{rate}.k6_us_per_request", result["cpu_s"] * 1e6 / max(counts["requests"], 1), "µs", note)

        if "memory" in suites:
            for protocol in protocols:
                url, version = PROTOCOLS[protocol]
                peaks = {}
                for users in sizes:
                    # Mostly idle: every user sends one request per 10 s, after a 10 s ramp-up.
                    path = plan(args.out, f"memory-{protocol}-{users}", url, version, users, memory_seconds, 10_000, ramp_s=10)
                    result, summary = bt(args, args.out, path)
                    peaks[users] = result["rss_mb"]
                    record(f"memory.{protocol}.{users}.peak_mb", result["rss_mb"], "MB", f"{summary['requests']} requests, {summary['errors']} errors")
                    results[f"memory.{protocol}.{users}.errors"] = summary["errors"]
                if len(peaks) > 1:
                    low, high = min(peaks), max(peaks)
                    record(f"memory.{protocol}.per_user_kb", (peaks[high] - peaks[low]) * 1024 / (high - low), "KB", f"growth from {low} to {high} users")
    finally:
        target.terminate()

    machine = {"system": platform.system(), "machine": platform.machine(), "cpus": os.cpu_count(), "quick": args.quick, "target_cores": args.target_cores, "client_cores": args.client_cores}
    try:
        machine["commit"] = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
        machine["dirty"] = bool(subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True).stdout.strip())
    except OSError:
        pass
    (args.out / "results.json").write_text(json.dumps({"machine": machine, "results": results}, indent=2))
    table = ["| Measurement | Value | Unit | Notes |", "|---|---:|---|---|"] + [f"| `{k}` | {v:.2f} | {u} | {n} |" for k, v, u, n in rows]
    (args.out / "results.md").write_text("\n".join(table) + "\n")
    print(f"\nwritten: {args.out / 'results.json'} and results.md")

    errors = {k: v for k, v in results.items() if k.endswith("errors") and v}
    if errors:
        print("requests failed in:", ", ".join(sorted(errors)), file=sys.stderr)
    if args.check:
        budgets = json.loads(args.check.read_text())
        slack = 1 + budgets.get("tolerance", 0.15)
        # Sub-millisecond start-up times vary by more than a percentage allows: they also get
        # an absolute margin.
        margin = budgets.get("startupMarginMs", 0.0)
        allowed = lambda key, limit: max(limit * slack, limit + margin) if key.endswith("_ms") else limit * slack
        over = [(k, results[k], limit) for k, limit in budgets["max"].items() if k in results and results[k] > allowed(k, limit)]
        missing = [k for k in budgets["max"] if k not in results]
        for key, value, limit in over:
            print(f"OVER BUDGET {key}: {value:.2f} > {limit} (+{(slack - 1) * 100:.0f}%)", file=sys.stderr)
        if missing:
            print(f"not measured in this run: {len(missing)} budgeted numbers", file=sys.stderr)
        if over or errors:
            sys.exit(1)
        print(f"within budget: {len(budgets['max']) - len(missing)} numbers checked")


if __name__ == "__main__":
    main()
