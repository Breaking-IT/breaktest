"""Capture a macOS BreakTest process at the HTTPS capacity benchmark barrier."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile

from run import HERE, descriptor_limit


def message(peer, timeout):
    if not select.select([peer.stdout], [], [], timeout)[0]:
        raise TimeoutError("Peer did not reach the expected barrier")
    return json.loads(peer.stdout.readline())


def capture(folder, certs, binary, users, logging):
    folder.mkdir()
    sockets = 6 * users
    # One VU starts every 5 ms. Malloc stack logging slows the client several times over.
    slow = 4 if logging else 1
    reach_barrier = slow * max(120, 60 + 0.01 * users)
    finish = slow * max(60, 30 + 0.01 * users)
    with subprocess.Popen(["node", HERE / "peer.mjs", certs / "cert", certs / "key",
                           str(sockets), "1", "profile"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as peer:
        try:
            url, = message(peer, 10)
            script = (HERE / "workload.ts.in").read_text()
            for key, value in {"BASE_URL": url, "USERS": users, "RAMP": 5 * users, "IDLE": "false",
                               '"90s"': '"10m"', '"2m"': '"12m"'}.items():
                script = script.replace(key, str(value))
            (folder / "breaktest.config.ts").write_text(script)
            env = dict(os.environ)
            env.pop("MallocStackLogging", None)
            if logging:
                env["MallocStackLogging"] = "1"
            with (folder / "client.log").open("w") as output, subprocess.Popen(
                [binary, "run", folder, "--test", "capacity", "--insecure", "--format", "json"],
                stdout=output, stderr=subprocess.STDOUT, env=env
            ) as client:
                try:
                    barrier = message(peer, reach_barrier)
                    if barrier.get("waiting") != sockets:
                        raise RuntimeError(f"Unexpected barrier: {barrier}")
                    pid = str(client.pid)
                    commands = {"rss-kib": ["ps", "-o", "rss=", "-p", pid],
                                "vmmap": ["vmmap", "-summary", pid],
                                "heap": ["heap", "--sortBySize", "--noContent", pid]}
                    if logging:
                        commands["allocations"] = ["malloc_history", pid, "-allBySize"]
                    for name, cmd in commands.items():
                        with (folder / f"{name}.txt").open("w") as log:
                            subprocess.run(cmd, stdout=log, stderr=subprocess.STDOUT,
                                           timeout=180, check=True)
                    peer.stdin.write(b"release\n")
                    peer.stdin.flush()
                    if client.wait(timeout=finish):
                        raise RuntimeError(f"Client failed; see {folder / 'client.log'}")
                finally:
                    if client.poll() is None:
                        client.kill()
        finally:
            peer.terminate()
    with (folder / "client.log").open() as output:
        summary = json.loads(list(output)[-1])
    counts = {r["name"]: r["count"] for r in summary["rows"]}
    if (summary["errors"] or summary["interrupted"] or summary["scriptErrors"]
            or counts.get("hold") != sockets or counts.get("branch finished") != 5 * users):
        raise RuntimeError(f"Incomplete trial: {summary}")
    print(folder.name, barrier, counts, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--users", type=int, default=1024)
    parser.add_argument("--bt", type=Path, default=HERE.parents[1] / "target/release/bt")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.users < 1:
        parser.error("--users must be positive")
    needed = args.users * 6 + 256
    if descriptor_limit(needed) < needed:
        parser.error(f"trial needs a file descriptor limit of at least {needed}")
    folder = args.out.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    binary = args.bt.resolve()
    (folder / "binary.sha256").write_text(hashlib.sha256(binary.read_bytes()).hexdigest() + "\n")
    with tempfile.TemporaryDirectory() as tmp:
        certs = Path(tmp)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=localhost", "-keyout", certs / "key", "-out", certs / "cert"],
                       check=True, stderr=subprocess.PIPE)
        for logging in (False, True):
            capture(folder / ("stacks" if logging else "control"), certs, binary, args.users, logging)


if __name__ == "__main__":
    main()
