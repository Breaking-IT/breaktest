"""Compare client CPU while receiving large response bodies; alternate binary order per pair."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import urllib.request

from cpu_compare import child_cpu
from run import HERE

USERS, LOOPS = 32, 16


def receive(binary, work, url, size, stats_port):
    (work / "breaktest.config.ts").write_text(f"""
import {{flow,defineProject}} from "breaktest";
export const receive = flow({{name:"receive"}}, async vu => {{
    const response = await vu.get("{url}/", {{name:"get", response:"keep", check:{{status:200}}}});
    const bytes = response.bytes();
    if (bytes.length !== {size} || bytes[0] !== 120 || bytes[{size - 1}] !== 120) throw new Error("damaged body");
}});
export default defineProject({{profiles:{{p:{{http:{{version:"1.1"}}}}}},
tests:{{cpu:{{profile:"p",duration:"5m",flows:[{{flow:receive,loops:{LOOPS},
stages:[{{users:{USERS},ramp:"1s"}}]}}]}}}}}});
""")
    def served():
        with urllib.request.urlopen(f"http://127.0.0.1:{stats_port}/__stats") as response:
            return json.load(response)["requests"]

    before = served()
    start = child_cpu()
    result = subprocess.run([binary, "run", work, "--test", "cpu", "--insecure", "--format", "json"],
                            capture_output=True, text=True, check=True)
    seconds = child_cpu() - start
    summary = json.loads(result.stdout.splitlines()[-1])
    expected = USERS * LOOPS
    if (any(summary[key] for key in ("errors", "scriptErrors", "interrupted")) or
            summary["requests"] != expected or served() - before != expected):
        raise RuntimeError(f"Incomplete trial: {summary}")
    return seconds


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=6)
    parser.add_argument("--body-bytes", type=int, default=4 * 1024 * 1024)
    parser.add_argument("--http-port", type=int, default=28880)
    parser.add_argument("--https-port", type=int, default=28843)
    args = parser.parse_args()
    if min(args.pairs, args.body_bytes) < 1:
        parser.error("--pairs and --body-bytes must be positive")
    binaries = [("before", args.before.resolve()), ("after", args.after.resolve())]
    urls = {"http": f"http://127.0.0.1:{args.http_port}", "https": f"https://127.0.0.1:{args.https_port}"}
    target = HERE.parents[1] / "target/release/examples/bench_target"
    rows = []
    with tempfile.TemporaryDirectory() as folder, subprocess.Popen(
            [target, "--http", str(args.http_port), "--https", str(args.https_port),
             "--body", str(args.body_bytes)], stdout=subprocess.PIPE) as server:
        try:
            if not server.stdout.readline():
                raise RuntimeError("benchmark target failed to start")
            for index in range(args.pairs):
                for protocol, url in urls.items():
                    for name, binary in (binaries if index % 2 == 0 else reversed(binaries)):
                        cpu = receive(binary, Path(folder), url, args.body_bytes, args.http_port)
                        rows.append({"pair": index + 1, "protocol": protocol, "build": name, "cpu": cpu})
                        args.out.write_text(json.dumps(rows, indent=2) + "\n")
                        print(protocol, index + 1, name, round(cpu, 3), flush=True)
        finally:
            server.terminate()


if __name__ == "__main__":
    main()
