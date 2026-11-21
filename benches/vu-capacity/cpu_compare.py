"""Compare client CPU at fixed work; alternate binary order on each paired run."""
import argparse
import json
import re
import shlex
from pathlib import Path
import resource
import subprocess
import tempfile
import urllib.request

from run import HERE, measure, peer


def child_cpu():
    used = resource.getrusage(resource.RUSAGE_CHILDREN)
    return used.ru_utime + used.ru_stime


def barrier(binary, work, users):
    with peer(work, users, (users + 2047) // 2048) as urls:
        start = child_cpu()
        rss = measure(binary, work, users, "loaded", urls)
        seconds = child_cpu() - start  # The peer is still running. Only bt has been reaped.
    return {"requests": 6 * users, "cpuSeconds": seconds, "peakBytes": rss}


def requests(binary, work, kind, port, stats_port):
    h3 = kind == "h3-connect"
    users, loops = (1024, 1) if h3 else (128, 1024)
    get = f'await vu.get("https://127.0.0.1:{port}/", {{name:"get", check:{{status:200}}}});'
    body = get if h3 else 'await vu.retry({times:1}, async () => { ' + get + ' });'
    (work / "breaktest.config.ts").write_text(f"""
import {{flow,defineProject}} from "breaktest";
export const cpu = flow({{name:"cpu"}}, async vu => {{ {body} }});
export default defineProject({{profiles:{{p:{{http:{{version:"{'3' if h3 else '1.1'}"}}}}}},
tests:{{cpu:{{profile:"p",duration:"2m",flows:[{{flow:cpu,loops:{loops},
stages:[{{users:{users},ramp:"{2 if h3 else 1}s"}}]}}]}}}}}});
""")
    def stats():
        with urllib.request.urlopen(f"http://127.0.0.1:{stats_port}/__stats") as response:
            return json.load(response)

    before = stats()
    start = child_cpu()
    result = subprocess.run([binary, "run", work, "--test", "cpu", "--insecure", "--format", "json"],
                            capture_output=True, text=True, check=True)
    seconds = child_cpu() - start
    after = stats()
    summary = json.loads(result.stdout.splitlines()[-1])
    expected = users * loops
    if (any(summary[key] for key in ("errors", "scriptErrors", "interrupted")) or
            summary["requests"] != expected or after["requests"] - before["requests"] != expected or
            after["connections"] - before["connections"] != users + 1):
        raise RuntimeError(f"Incomplete {kind} trial: {summary}, peer {before} -> {after}")
    return {"requests": expected, "cpuSeconds": seconds}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=6)
    parser.add_argument("--users", type=int, default=1536)
    parser.add_argument("--profiles", nargs="+", choices=["loaded", "h3-connect", "retry"],
                        default=["loaded", "h3-connect", "retry"])
    parser.add_argument("--http-port", type=int, default=28780)
    parser.add_argument("--https-port", type=int, default=28743)
    parser.add_argument("--hardware-counters", action="store_true",
                        help="use macOS /usr/bin/time -l for retired instructions and CPU cycles")
    args = parser.parse_args()
    if min(args.pairs, args.users) < 1:
        parser.error("--pairs and --users must be positive")
    needed = args.users * 6 + 256 if "loaded" in args.profiles else 2048
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft != resource.RLIM_INFINITY and soft < needed:
        if hard != resource.RLIM_INFINITY and hard < needed:
            parser.error(f"this run needs a file descriptor limit of at least {needed}")
        resource.setrlimit(resource.RLIMIT_NOFILE, (needed, hard))
    binaries = [("before", args.before.resolve()), ("after", args.after.resolve())]
    rows = []
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=localhost", "-keyout", work / "key", "-out", work / "cert"],
                       stderr=subprocess.PIPE, check=True)
        time_log = work / "time.log"
        if args.hardware_counters:
            wrapped = []
            for name, binary in binaries:
                wrapper = work / f"time-{name}"
                wrapper.write_text("#!/bin/sh\nexec /usr/bin/time -l -o "
                                   + shlex.quote(str(time_log)) + " " + shlex.quote(str(binary)) + ' "$@"\n')
                wrapper.chmod(0o700)
                wrapped.append((name, wrapper))
            binaries = wrapped
        target = HERE.parents[1] / "target/release/examples/bench_target"
        with subprocess.Popen([target, "--http", str(args.http_port), "--https", str(args.https_port)],
                              stdout=subprocess.PIPE) as server:
            try:
                if not server.stdout.readline():
                    raise RuntimeError("benchmark target failed to start")
                for index in range(args.pairs):
                    for kind in args.profiles:
                        for name, binary in (binaries if index % 2 == 0 else reversed(binaries)):
                            row = (barrier(binary, work, args.users) if kind == "loaded" else
                                   requests(binary, work, kind, args.https_port, args.http_port))
                            if args.hardware_counters:
                                counters = time_log.read_text()
                                for key, label in (("instructions", "instructions retired"), ("cycles", "cycles elapsed")):
                                    match = re.search(r"^\s*(\d+)\s+" + label + "$", counters, re.M)
                                    if not match:
                                        raise RuntimeError(f"Missing CPU counter: {label}")
                                    row[key] = int(match[1])
                            row.update(profile=kind, pair=index + 1, build=name)
                            rows.append(row)
                            args.out.write_text(json.dumps(rows, indent=2) + "\n")
                            print(kind, index + 1, name, round(row["cpuSeconds"], 3), flush=True)
            finally:
                server.terminate()


if __name__ == "__main__":
    main()
