"""Run equivalent k6 and Gatling workloads against the VU capacity peer."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

from run import HERE, checkpoint, descriptor_limit, identify, loaded_users, reporter, search

JVM = ["-Xmx1G", "-XX:+UseG1GC", "-XX:+ParallelRefProcEnabled", "-XX:MaxInlineLevel=20",
       "-XX:MaxTrivialSize=12", "--add-opens=java.base/java.nio=ALL-UNNAMED",
       "--add-opens=java.base/jdk.internal.misc=ALL-UNNAMED",
       "--add-opens=java.base/java.lang=ALL-UNNAMED", "--sun-misc-unsafe-memory-access=allow",
       "--enable-native-access=ALL-UNNAMED", "-Dgatling.http.requestTimeout=90000"]


def client_environment():
    return {k: v for k, v in os.environ.items() if not k.startswith(
        ("K6_", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"))}


def measure(tool, folder, users, profile, urls=("https://127.0.0.1:0",)):
    url = ",".join(urls)
    env = client_environment()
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


def tool_version(tool, folder):
    """The version of the measured client, so that a resume does not mix two of them."""
    env = client_environment()
    if tool == "k6":
        version = subprocess.run(["k6", "version"], env=env, capture_output=True, text=True, check=True)
        return version.stdout.splitlines()[0]
    entries = (folder / "classpath").read_text().strip().split(os.pathsep)
    jars = [m[1] for entry in entries
            if (m := re.fullmatch(r"gatling-app-([0-9][^/]*)\.jar", Path(entry).name))]
    if len(jars) != 1:
        return None
    java = subprocess.run(["java", "-version"], env=env, capture_output=True, text=True, check=True)
    for line in java.stderr.splitlines():
        if re.match(r'^(?:openjdk|java) version "[^"]+"', line):
            return f"gatling {jars[0]}, {line}"
    return None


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
    parser.add_argument("--resume", action="store_true",
                        help="reuse the peaks already in --out, measured with the same client")
    args = parser.parse_args()
    tool = args.tool
    max_loaded = loaded_users(descriptor_limit(131072))
    resumed = args.resume and args.out.exists()
    results = checkpoint(args.out, args.resume, tool)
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
        identify(results, args.out, resumed, toolVersion=tool_version(tool, folder))
        for profile in args.profiles:
            search(tool, folder, profile, measure, reporter(results, profile, args.out),
                   origins_for=gatling_origins if tool == "gatling" else None,
                   known=results["profiles"].get(profile), max_loaded=max_loaded)


if __name__ == "__main__":
    main()
