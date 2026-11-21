"""Run equivalent k6 and Gatling workloads against the VU capacity peer."""
import argparse
import json
import os
from pathlib import Path
import platform
import resource
import shutil
import subprocess
import sys
import tempfile

from run import HERE, search

JVM = ["-Xmx1G", "-XX:+UseG1GC", "-XX:+ParallelRefProcEnabled", "-XX:MaxInlineLevel=20",
       "-XX:MaxTrivialSize=12", "--add-opens=java.base/java.nio=ALL-UNNAMED",
       "--add-opens=java.base/jdk.internal.misc=ALL-UNNAMED",
       "--add-opens=java.base/java.lang=ALL-UNNAMED", "--sun-misc-unsafe-memory-access=allow",
       "--enable-native-access=ALL-UNNAMED", "-Dgatling.http.requestTimeout=90000"]


def measure(tool, folder, users, profile, urls=("https://127.0.0.1:0",)):
    url = ",".join(urls)
    env = {k: v for k, v in os.environ.items() if not k.startswith(
        ("K6_", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"))}
    result = folder / "summary.json"
    result.unlink(missing_ok=True)
    if tool == "k6":
        env.update(PROFILE=profile, USERS=str(users), URL=url, RESULT=str(result))
        command = ["k6", "run", "--quiet", "--no-usage-report", HERE / "capacity-k6.js"]
    else:
        classes = str(folder) + os.pathsep + (folder / "classpath").read_text().strip()
        command = ["java", *JVM, f"-Dusers={users}", f"-Dloaded={str(profile == 'loaded').lower()}",
                   f"-Dbase={url}", "-cp", classes, "io.gatling.app.Gatling", "-s", "Capacity",
                   "-nr", "-rf", folder / "reports"]
    with tempfile.TemporaryFile() as log:
        with subprocess.Popen(command, cwd=folder, env=env, stdout=log, stderr=subprocess.STDOUT) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        log.seek(0)
        output = log.read().decode(errors="replace")
    if child.returncode or (tool == "gatling" and "CAPACITY VERIFIED" not in output):
        raise RuntimeError(f"{tool} {profile} {users} failed:\n{output[-5000:]}")
    if tool == "k6":
        data = json.loads(result.read_text())
        if not data["valid"] or data["iterations"] != users:
            raise RuntimeError(f"Incomplete k6 trial: {data}")
    return usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024)


def gatling_origins(users):
    # Spread large trials over origin ports before ephemeral ports limit concurrency.
    users_per_origin = 2000 if users > 11000 else 6600
    return (users + users_per_origin - 1) // users_per_origin


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool", choices=["k6", "gatling"], required=True)
    parser.add_argument("--profiles", nargs="+", choices=["loaded", "idle"], default=["loaded", "idle"])
    parser.add_argument("--gatling-classpath", type=Path, help="dependency:build-classpath output")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    tool = args.tool
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    target = 131072 if hard == resource.RLIM_INFINITY else min(hard, 131072)
    if 0 <= soft < target:
        resource.setrlimit(resource.RLIMIT_NOFILE, (target, hard))
    results = {"platform": platform.platform(), "logicalCPUs": os.cpu_count(), "tool": tool, "profiles": {}}
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=localhost", "-keyout", folder / "key", "-out", folder / "cert"],
                       check=True, stderr=subprocess.PIPE)
        if tool == "gatling":
            classpath = folder / "classpath"
            if args.gatling_classpath:
                shutil.copyfile(args.gatling_classpath, classpath)
            else:
                subprocess.run(["mvn", "-q", "-f", HERE.parent / "users-https/pom.xml",
                                "dependency:build-classpath", f"-Dmdep.outputFile={classpath}"], check=True)
            subprocess.run(["javac", "-cp", classpath.read_text().strip(), "-d", folder,
                            HERE / "Capacity.java"], check=True)
            shutil.copyfile(HERE.parent / "users-https/src/logback.xml", folder / "logback.xml")
        for profile in args.profiles:
            def report(trials, brackets):
                results["profiles"][profile] = {"peakBytes": trials, "budgets": brackets}
                args.out.write_text(json.dumps(results, indent=2) + "\n")
            search(tool, folder, profile, measure, report, origins_for=gatling_origins if tool == "gatling" else None)


if __name__ == "__main__":
    main()
