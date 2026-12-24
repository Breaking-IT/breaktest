"""Build and boot-test a private Marketplace source AMI using the AWS CLI."""

import argparse
from contextlib import ExitStack
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time
import urllib.request
import uuid

from browser_test import browser_test

HERE = Path(__file__).resolve().parent
BASELINE = json.loads((HERE / "baseline.json").read_text())
REGION = BASELINE["region"]


def aws(*args):
    raw = subprocess.check_output(
        ["aws", "--region", REGION, "--output", "json", *args]
    )
    return json.loads(raw) if raw.strip() else {}


def ec2(*args):
    return aws("ec2", *args)


def download(version, archive, arch="arm64"):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Supply a stable release version without v")
    url = f"https://api.github.com/repos/Breaking-IT/breaktest/releases/tags/v{version}"
    with urllib.request.urlopen(url, timeout=30) as response:
        release = json.load(response)
    if release["draft"] or release["prerelease"]:
        raise ValueError("Expected a published stable release")
    name = f"bt-{version}-linux-{arch}.tar.gz"
    (asset,) = [a for a in release["assets"] if a["name"] == name]
    subprocess.run(
        [
            "curl",
            "-fsSL",
            "--proto",
            "=https",
            "--retry",
            "3",
            "--max-time",
            "180",
            "-o",
            archive,
            asset["browser_download_url"],
        ],
        check=True,
    )
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    if asset["digest"] != "sha256:" + digest:
        raise ValueError("Release digest mismatch")
    if (
        arch == "arm64"
        and version == BASELINE["version"]
        and digest != BASELINE["sha256"]
    ):
        raise ValueError("The baseline release archive has changed")
    return digest


def wait_ssh(ssh, previous=None):
    for _ in range(60):
        result = subprocess.run(
            [*ssh, "cat /proc/sys/kernel/random/boot_id"],
            capture_output=True,
            text=True,
            timeout=40,
        )
        boot = result.stdout.strip()
        if result.returncode == 0 and boot and boot != previous:
            subprocess.run(
                [*ssh, "cloud-init status --wait --long"], check=True, timeout=300
            )
            return boot
        time.sleep(5)
    raise RuntimeError("No new boot over SSH")


def build(
    version,
    account,
    directory,
    work,
    cleanup,
    candidate=None,
    size="c8g.medium",
    client=None,
):
    state = {"region": REGION, "version": version, "run": "bt-" + uuid.uuid4().hex[:16]}

    def record(**fields):
        state.update(fields)
        path = directory / "ledger.tmp"
        path.write_text(json.dumps(state, indent=2) + "\n")
        path.replace(directory / "ledger.json")
        print(fields, flush=True)

    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Supply a stable release version without v")
    if aws("sts", "get-caller-identity")["Account"] != account:
        raise ValueError("Wrong AWS account")
    if candidate:
        source = json.loads(candidate.read_text())
        if source["version"] != version or source["region"] != REGION:
            raise ValueError("Candidate version or region mismatch")
        ami = source["ami"]
        (base,) = ec2("describe-images", "--owners", "self", "--image-ids", ami)[
            "Images"
        ]
        if base["Name"] != f"BreakTest-{version}-arm64-{source['run']}":
            raise ValueError("Candidate name mismatch")
        record(ami=ami, base=source["base"], sha256=source["sha256"])
    else:
        archive = work / "bt.tar.gz"
        digest = download(version, archive)
        images = ec2(
            "describe-images",
            "--owners",
            "099720109477",
            "--filters",
            f"Name=name,Values={BASELINE['base_name']}",
            "Name=architecture,Values=arm64",
            "Name=state,Values=available",
            "Name=virtualization-type,Values=hvm",
            "Name=root-device-type,Values=ebs",
        )["Images"]
        if len(images) != 1 or images[0]["ImageId"] != BASELINE["base"]:
            raise RuntimeError(
                "Expected one pinned Canonical Ubuntu Minimal 26.04 ARM64 image"
            )
        base = images[0]
        record(base=base["ImageId"], sha256=digest)
    with urllib.request.urlopen(
        "https://checkip.amazonaws.com", timeout=15
    ) as response:
        ip = ipaddress.IPv4Address(response.read().decode().strip())
    (vpc,) = ec2("describe-vpcs", "--filters", "Name=is-default,Values=true")["Vpcs"]
    run = state["run"]
    group = ec2(
        "create-security-group",
        "--group-name",
        run,
        "--description",
        "BreakTest temporary AMI validation",
        "--vpc-id",
        vpc["VpcId"],
    )["GroupId"]
    cleanup.callback(ec2, "delete-security-group", "--group-id", group)
    record(group=group)
    ec2(
        "authorize-security-group-ingress",
        "--group-id",
        group,
        "--protocol",
        "tcp",
        "--port",
        "22",
        "--cidr",
        f"{ip}/32",
    )

    def launch(role, image, size):
        name = f"{run}-{role}"
        key = work / name
        pair = ec2("create-key-pair", "--key-name", name, "--key-type", "ed25519")
        cleanup.callback(ec2, "delete-key-pair", "--key-name", name)
        record(**{role + "_key": name})
        key.write_text(pair["KeyMaterial"])
        key.chmod(0o600)
        mapping = [
            {
                "DeviceName": base["RootDeviceName"],
                "Ebs": {
                    "VolumeSize": BASELINE["root_gib"],
                    "VolumeType": "gp3",
                    "DeleteOnTermination": True,
                },
            }
        ]
        instance = ec2(
            "run-instances",
            "--image-id",
            image,
            "--instance-type",
            size,
            "--key-name",
            name,
            "--security-group-ids",
            group,
            "--client-token",
            name,
            "--metadata-options",
            "HttpTokens=required,HttpEndpoint=enabled",
            "--block-device-mappings",
            json.dumps(mapping),
            "--tag-specifications",
            f"ResourceType=instance,Tags=[{{Key=Name,Value={name}}}]",
        )["Instances"][0]
        iid = instance["InstanceId"]
        cleanup.callback(ec2, "wait", "instance-terminated", "--instance-ids", iid)
        cleanup.callback(ec2, "terminate-instances", "--instance-ids", iid)
        record(**{role: iid})
        ec2("wait", "instance-running", "--instance-ids", iid)
        info = ec2("describe-instances", "--instance-ids", iid)["Reservations"][0][
            "Instances"
        ][0]
        record(
            **{
                role + "_volumes": [
                    d["Ebs"]["VolumeId"] for d in info["BlockDeviceMappings"]
                ]
            }
        )
        ssh = [
            "ssh",
            "-F",
            "/dev/null",
            "-i",
            str(key),
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ConnectionAttempts=3",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-o",
            f"UserKnownHostsFile={key}.hosts",
            "ubuntu@" + info["PublicIpAddress"],
        ]
        boot = wait_ssh(ssh)
        return iid, ssh, boot

    if not candidate:
        builder, ssh, builder_boot = launch("builder", base["ImageId"], "c8g.medium")
        with archive.open("rb") as stream:
            subprocess.run(
                [*ssh, "cat >/tmp/bt.tar.gz"], stdin=stream, check=True, timeout=300
            )
        for script, args in [
            ("install.sh", f"{digest} {version}"),
            ("configure.sh", ""),
        ]:
            subprocess.run(
                [*ssh, "sudo bash -s -- " + args],
                input=(HERE / script).read_bytes(),
                check=True,
                timeout=1800,
            )
        subprocess.run(
            [*ssh, "sudo bash -s"],
            input=(HERE / "network.sh").read_bytes(),
            check=True,
            timeout=120,
        )
        subprocess.run(
            [*ssh, "sudo systemd-run --on-active=3s /usr/bin/systemctl reboot"],
            check=True,
            timeout=40,
        )
        wait_ssh(ssh, builder_boot)
        subprocess.run(
            [*ssh, "sudo bash -s"],
            input=(HERE / "seal.sh").read_bytes(),
            check=True,
            timeout=300,
        )
        ec2("stop-instances", "--instance-ids", builder)
        ec2("wait", "instance-stopped", "--instance-ids", builder)
        ami = ec2(
            "create-image",
            "--instance-id",
            builder,
            "--no-reboot",
            "--name",
            f"BreakTest-{version}-arm64-{run}",
        )["ImageId"]
        record(ami=ami)
    ec2("wait", "image-available", "--image-ids", ami)
    (image,) = ec2("describe-images", "--owners", "self", "--image-ids", ami)["Images"]
    (disk,) = [d for d in image["BlockDeviceMappings"] if "Ebs" in d]
    record(snapshot=disk["Ebs"]["SnapshotId"])
    if image["Public"] or image["Architecture"] != "arm64" or disk["Ebs"]["Encrypted"]:
        raise RuntimeError("Expected a private ARM64 AMI with unencrypted snapshot")
    if (
        image.get("ImdsSupport") != "v2.0"
        or disk["Ebs"]["VolumeSize"] != BASELINE["root_gib"]
    ):
        raise RuntimeError("Expected IMDSv2 and the baseline root volume size")

    record(test_size=size)
    tester, ssh, boot = launch("tester", ami, size)
    for phase in ("first_boot", "reboot"):
        if phase == "reboot":
            # Use guest reboot so the builder role needs no EC2 reboot permission.
            subprocess.run(
                [*ssh, "sudo systemd-run --on-active=3s /usr/bin/systemctl reboot"],
                check=True,
                timeout=40,
            )
            boot = wait_ssh(ssh, boot)
        check = (HERE / "verify.sh").read_bytes()
        subprocess.run(
            [*ssh, f"bash -s -- {version}"], input=check, check=True, timeout=210
        )
        subprocess.run(
            [
                *ssh,
                'export BT_LOAD_GENERATOR_TOKEN="$(sudo cat /var/lib/breaktest/token)"; python3 -',
            ],
            input=(HERE / "smoke.py").read_bytes(),
            check=True,
            timeout=120,
        )
        if client:
            browser_test(ssh, client)
            record(**{phase + "_browser": "passed"})
        if phase == "first_boot":
            with (directory / "packages.tsv").open("wb") as inventory:
                subprocess.run(
                    [*ssh, """dpkg-query -W -f='${Package}\t${Version}\n'"""],
                    stdout=inventory,
                    check=True,
                    timeout=60,
                )
        record(**{phase: boot})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("--account", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument(
        "--retest",
        type=Path,
        help="Reuse a previous build ledger and skip image creation",
    )
    parser.add_argument(
        "--test-size", choices=["c8g.medium", "t4g.medium"], default="c8g.medium"
    )
    parser.add_argument(
        "--client", type=Path, help="Local bt executable for a browser test over SSH"
    )
    args = parser.parse_args()

    def interrupt(signum, frame):
        raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, interrupt)
    os.umask(0o077)
    args.output.mkdir()
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        build(
            args.version,
            args.account,
            args.output,
            Path(tmp),
            stack,
            args.retest,
            args.test_size,
            args.client,
        )
    (args.output / "PASS").touch()
