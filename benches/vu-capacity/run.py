"""Find measured VU counts within two client peak-RSS budgets on macOS or Linux."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import platform
import resource
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
BUDGETS = (500_000_000, 1_000_000_000)
ATTEMPTS = 3


def descriptor_limit(wanted):
    """Raise the soft file descriptor limit toward `wanted`; return the limit in effect."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft == resource.RLIM_INFINITY:
        return wanted
    ceiling = wanted if hard == resource.RLIM_INFINITY else min(wanted, hard)
    if sys.platform == "darwin":
        # macOS refuses a soft limit above this, even with an unlimited hard limit.
        answer = subprocess.run(["sysctl", "-n", "kern.maxfilesperproc"], capture_output=True, text=True)
        if answer.returncode == 0:
            ceiling = min(ceiling, int(answer.stdout))
    if ceiling > soft:
        try:
            resource.setrlimit(resource.RLIMIT_NOFILE, (ceiling, hard))
        except (ValueError, OSError):
            pass
    return resource.getrlimit(resource.RLIMIT_NOFILE)[0]


def loaded_users(descriptors):
    """The loaded VUs a client can hold: six sockets each, beside its own files."""
    return (descriptors - 256) // 6


@contextmanager
def peer(folder, users, origins=1):
    with subprocess.Popen(["node", HERE / "peer.mjs", folder / "cert", folder / "key",
                           str(6 * users), str(origins)], stdout=subprocess.PIPE, text=True) as server:
        try:
            yield json.loads(server.stdout.readline())
        finally:
            server.terminate()


def measure(binary, folder, users, profile, urls=("https://127.0.0.1:0",)):
    config = (HERE / "workload.ts.in").read_text().replace("USERS", str(users))
    config = config.replace("RAMP", str(0 if profile == "idle" else users * 5))
    config = config.replace("IDLE", str(profile == "idle").lower()).replace("BASE_URL", urls[0])
    if len(urls) > 1:
        # Assign one origin per VU while spreading ephemeral ports across listeners.
        config = config.replace('"' + urls[0] + '/hold"',
                                f'{json.dumps(urls)}[vu.id % {len(urls)}] + "/hold"')
    (folder / "breaktest.config.ts").write_text(config)
    command = [binary, "run", folder, "--test", "capacity", "--insecure", "--format", "json"]
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen(command, stdout=output) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        output.seek(0)
        lines = output.readlines()
    if child.returncode or not lines:
        raise RuntimeError(f"bt exited {child.returncode}: {lines[-1:]}")
    summary = json.loads(lines[-1])
    counts = {row["name"]: row["count"] for row in summary["rows"]}
    expected = {"awake": users} if profile == "idle" else {"hold": 6 * users, "branch finished": 5 * users}
    if (summary["errors"] or summary["scriptErrors"] or summary["interrupted"] or
            any(counts.get(key) != value for key, value in expected.items())):
        raise RuntimeError(f"Incomplete workload: {summary}")
    if profile == "idle" and summary["seconds"] >= 6:
        raise RuntimeError("Sleep intervals could not be verified to overlap")
    return usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)


def search(binary, folder, profile, measure_trial=measure, report=None, origins_for=None,
           known=None, max_loaded=None):
    """`known` holds peaks of an earlier, interrupted search of the same client to reuse.
    `max_loaded` is the largest loaded VU count the file descriptor limit allows."""
    trials = dict(known or {})
    brackets = {}
    excluded = []

    def trial(users):
        if profile == "idle":
            return measure_trial(binary, folder, users, profile)
        with peer(folder, users, origins_for(users) if origins_for else 1) as urls:
            return measure_trial(binary, folder, users, profile, urls)

    def probe(users):
        if users not in trials:
            if profile == "loaded" and max_loaded is not None and users > max_loaded:
                raise SystemExit(f"{users} loaded VUs need more file descriptors than this shell allows "
                                 f"({max_loaded} VUs fit). Raise the limit to search further.")
            for attempt in range(1, ATTEMPTS + 1):
                try:
                    peak = trial(users)
                    break
                except RuntimeError as error:
                    # A trial that did not complete its workload says nothing about memory.
                    excluded.append({"users": users, "attempt": attempt, "reason": str(error)[:300]})
                    if report:
                        report(trials, brackets, excluded)
                    print(f"{profile} {users} VUs: attempt {attempt} excluded: {str(error)[:200]}", flush=True)
                    if attempt == ATTEMPTS:
                        raise
            trials[users] = peak
            if report:
                report(trials, brackets, excluded)
            print(f"{profile} {users} VUs: {peak / 1e6:.1f} MB", flush=True)
        return trials[users]

    high = 32
    for budget in BUDGETS:
        while probe(high) <= budget:
            # Avoid doubling the peer's live socket count near a memory threshold.
            if trials[high] > 0.8 * budget:
                divisor = 10 if profile == "loaded" and high >= 10000 else 4
                high += max(1, high // divisor)
            else:
                high *= 2
        low = max((n for n, rss in trials.items() if rss <= budget), default=0)
        high = min(n for n, rss in trials.items() if n > low and rss > budget)
        while high - low > max(1, low // 20):
            middle = (low + high) // 2
            if probe(middle) <= budget:
                low = middle
            else:
                high = middle
        brackets[budget] = {"fitVUs": low, "overBudgetVUs": high}
        if report:
            report(trials, brackets, excluded)
        print(f"{profile} at {budget / 1e6:g} MB: {low} fit, {high} exceeded", flush=True)
    return {"peakBytes": trials, "budgets": brackets, "excludedTrials": excluded}


def earlier_peaks(path):
    """Peaks per profile from the output of an interrupted search, for `--resume`."""
    if not path.exists():
        return {}
    profiles = json.loads(path.read_text()).get("profiles", {})
    return {name: {int(users): peak for users, peak in data["peakBytes"].items()}
            for name, data in profiles.items()}


def reporter(result, profile, out):
    def report(trials, brackets, excluded):
        result["profiles"][profile] = {"peakBytes": trials, "budgets": brackets, "excludedTrials": excluded}
        out.write_text(json.dumps(result, indent=2) + "\n")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bt", type=Path, default=HERE.parents[1] / "target/release/bt")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--profiles", nargs="+", choices=("idle", "loaded"), default=["loaded", "idle"])
    parser.add_argument("--resume", action="store_true",
                        help="reuse the peaks already in --out, measured with the same client")
    args = parser.parse_args()
    max_loaded = loaded_users(descriptor_limit(65536))
    known = earlier_peaks(args.out) if args.resume else {}
    result = {"platform": platform.platform(), "logicalCPUs": os.cpu_count(), "profiles": {}}
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-subj", "/CN=localhost", "-days", "1", "-keyout", folder / "key",
                        "-out", folder / "cert"], check=True, stderr=subprocess.PIPE)
        for profile in args.profiles:
            search(args.bt.resolve(), folder, profile, report=reporter(result, profile, args.out),
                   origins_for=lambda users: (users + 2047) // 2048,
                   known=known.get(profile), max_loaded=max_loaded)


if __name__ == "__main__":
    main()
