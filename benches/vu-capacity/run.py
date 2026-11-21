"""Find measured VU counts within two client peak-RSS budgets on macOS or Linux."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import resource
import stat
import subprocess
import sys
import tempfile
import uuid
from xml.parsers.expat import ExpatError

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
    return max(0, (descriptors - 256) // 6)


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
    """Continue a profile checkpoint, reusing successful probes and prior failure history."""
    known = known or {}
    trials = {int(n): rss for n, rss in known.get("peakBytes", {}).items()}
    brackets = {int(b): edge for b, edge in known.get("budgets", {}).items()}
    excluded = list(known.get("excludedTrials", []))
    ceiling = max_loaded if profile == "loaded" else None

    def trial(users):
        if profile == "idle":
            return measure_trial(binary, folder, users, profile)
        with peer(folder, users, origins_for(users) if origins_for else 1) as urls:
            return measure_trial(binary, folder, users, profile, urls)

    def probe(users):
        if users not in trials:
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

    for budget in BUDGETS:
        if budget in brackets:
            edge = brackets[budget]
            upper = edge.get("overBudgetVUs")
            lower = edge["fitVUs"]
            if upper is not None and upper - lower <= max(1, lower // 20):
                continue
        low = max((n for n, rss in trials.items() if rss <= budget), default=0)
        high = min((n for n, rss in trials.items() if n > low and rss > budget), default=None)
        while high is None and (ceiling is None or low < ceiling):
            step = low
            if low and trials[low] > 0.8 * budget:
                divisor = 10 if profile == "loaded" and low >= 10000 else 4
                step = max(1, low // divisor)
            candidate = low + step if low else 32
            if ceiling is not None:
                candidate = min(candidate, ceiling)
            if probe(candidate) > budget:
                high = candidate
            else:
                low = candidate
        while high is not None and high - low > max(1, low // 20):
            middle = (low + high) // 2
            if ceiling is not None:
                middle = min(middle, ceiling)
                if middle <= low:
                    break
            if probe(middle) <= budget:
                low = middle
            else:
                high = middle
        brackets[budget] = {"fitVUs": low, "overBudgetVUs": high}
        if high is None:
            print(f"{profile} at {budget / 1e6:g} MB: at least {low} VUs fit "
                  f"(file descriptor ceiling: {ceiling} VUs)", flush=True)
        else:
            print(f"{profile} at {budget / 1e6:g} MB: {low} fit, {high} exceeded", flush=True)
        if report:
            report(trials, brackets, excluded)
    return {"peakBytes": trials, "budgets": brackets, "excludedTrials": excluded}


def host_id():
    """Store a benchmark-specific digest of the OS machine ID or macOS platform UUID."""
    try:
        if sys.platform == "darwin":
            data = subprocess.check_output(["/usr/sbin/ioreg", "-arc", "IOPlatformExpertDevice"])
            devices = plistlib.loads(data)
            if not isinstance(devices, list) or not devices or not isinstance(devices[0], dict):
                return None
            raw = devices[0].get("IOPlatformUUID")
            if not isinstance(raw, str):
                return None
        else:
            raw = Path("/etc/machine-id").read_text().strip()
        machine = uuid.UUID(raw)
        if machine.int:
            return hashlib.sha256(b"breaktest/vu-capacity/host:" + machine.bytes).hexdigest()
    except (OSError, ValueError, IndexError, KeyError, ExpatError, plistlib.InvalidFileException,
            subprocess.CalledProcessError):
        pass
    return None


def identify(result, path, resumed, **identity):
    """Record what produced a checkpoint. A resumed one must come from the same client and host:
    peaks of another build, tool version or machine do not belong in one search."""
    for key, value in identity.items():
        if resumed and (value is None or result.get(key) != value):
            raise SystemExit(f"Cannot resume {path}: {key} differs or is missing. "
                             "Use a new output for this client and host.")
        result[key] = value


def checkpoint(path, resume, tool, binary=None):
    identity = {"tool": tool}
    if binary is not None:
        digest = hashlib.sha256()
        with binary.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(chunk)
        identity["binarySha256"] = digest.hexdigest()
    resumed = resume and path.exists()
    result = json.loads(path.read_text()) if resumed else {"profiles": {}}
    identify(result, path, resumed, **identity, platform=platform.platform(),
             logicalCPUs=os.cpu_count(), hostId=host_id())
    return result


def reporter(result, profile, out):
    def report(trials, brackets, excluded):
        result["profiles"].setdefault(profile, {}).update(
            peakBytes=trials, budgets=brackets, excludedTrials=excluded)
        # A temporary file is private. Keep the mode of the file it replaces, or the umask's.
        if out.exists():
            mode = stat.S_IMODE(out.stat().st_mode)
        else:
            umask = os.umask(0)
            os.umask(umask)
            mode = 0o666 & ~umask
        fd, temporary = tempfile.mkstemp(dir=out.parent)
        path = Path(temporary)
        try:
            with os.fdopen(fd, "w") as stream:
                json.dump(result, stream, indent=2)
                stream.write("\n")
            path.chmod(mode)
            path.replace(out)
        finally:
            path.unlink(missing_ok=True)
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
    result = checkpoint(args.out, args.resume, "breaktest", args.bt.resolve())
    with tempfile.TemporaryDirectory() as work:
        folder = Path(work)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                        "-subj", "/CN=localhost", "-days", "1", "-keyout", folder / "key",
                        "-out", folder / "cert"], check=True, stderr=subprocess.PIPE)
        for profile in args.profiles:
            search(args.bt.resolve(), folder, profile, report=reporter(result, profile, args.out),
                   origins_for=lambda users: (users + 2047) // 2048,
                   known=result["profiles"].get(profile), max_loaded=max_loaded)


if __name__ == "__main__":
    main()
