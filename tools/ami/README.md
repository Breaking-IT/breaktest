# Build a BreakTest ARM64 source AMI

Use a published stable [CLI release](https://github.com/Breaking-IT/breaktest/releases).
The builder checks the Linux ARM64 archive against GitHub's asset SHA-256,
updates Canonical Ubuntu Minimal 26.04 and installs the CLI, bundled Node and
Playwright, and headless Chromium. The builder pins Canonical’s 20260821 ARM64 base and
applies current Ubuntu updates. December and November 2026 base launches
timed out before SSH became available. A December boot log showed networkd
waiting for connectivity. On reboot, cloud-init could run before the ENA interface appeared.
The build now waits for the adapter and udev naming before local cloud-init.
A DHCP fallback applies to ENA devices without earlier network configuration. Retest both instance
families before changing the base. The 8 GiB gp3 root disk includes the headless shell only. The build
removes Xvfb, Snap (including the SSM agent), kernel development headers,
profiling tools, unused dependencies, package caches, cloud-init state, builder
keys and the test token. SSH remains available to key-pair buyers. Studio
uses its own launch script for direct WSS on TCP 7357 and leaves port 22
closed in the security group. Each run records the base AMI and archive digest.

## Accepted private image and next release

[baseline.json](baseline.json) records the verified BreakTest 0.2.0 image
`ami-0b8a3bf69f5e97367` in us-east-1, source snapshot, Canonical image,
ARM64 archive SHA-256, booted kernel and previous image. Keep the AMI and
its snapshot for an exact copy. The accepted build started on Ubuntu
Minimal, then used a temporary intermediate image to fix ENA startup,
reboot and remove the old kernel. That intermediate image was retired.
The current builder runs those steps on the original disposable builder
before capture. Ubuntu package updates remain enabled, so later builds
can differ even for the same CLI release.

For each new stable CLI release, run **Build private ARM64 AMI** in GitHub
Actions with the version number, or use the following local equivalent.
Use a trusted machine with Python 3.10+, AWS CLI v2, curl, OpenSSH and the
matching `bt` CLI installed. Review the account and permissions below.
This creates billable EC2 resources and a private AMI.

```sh
export AWS_PROFILE=breaktest
aws sts get-caller-identity
VERSION=0.2.0  # replace with the new published version, without v
bash tools/ami/release.sh "$VERSION" YOUR_ACCOUNT_ID "$(command -v bt)" \
  "$HOME/bt-ami-$VERSION-01"
```

1. The script builds once and tests on c8g.medium. It passes the resulting
   ledger to the t4g.medium test. Both sizes run HTTP and browser flows
   before and after reboot. Require the top-level `PASS` and retain both
   ledgers, package inventories and logs. A failed second test can be
   retried with `--retest` and the original `c8g/ledger.json`.
2. Run the separate Studio WSS checks below against the candidate on
   both sizes before promoting it. Verify the app resolves the expected
   image and confirm termination in EC2. Restore the previous ID on failure.
3. For an accepted private release, copy the build ledger’s `run`, `ami`,
   `snapshot`, `version`, `base` and `sha256` into the baseline. Record the
   tested kernel and results, move the previous AMI to `rollback_ami`,
   and review the matching Studio change. Never copy temporary instance
   credentials. The workflow does not change Studio or publish a listing.

To retest the accepted image directly, pass `tools/ami/baseline.json` as
the build ledger. Use its recorded version. The AMI ID remains unchanged.

## Single-size build and prerequisites

On a trusted Linux machine with Python 3.10+, AWS CLI v2, curl and OpenSSH,
select the seller's AWS profile and independently confirm the account ID.
The default VPC in us-east-1 must provide public IPv4 addresses and internet
access. The runner needs a stable outbound IPv4 address and outbound SSH.
The build allows TCP 22 only from the runner's detected /32. It uses SSH
trust on first use and pins each host key through reboot.

```sh
export AWS_PROFILE=your-seller-profile
aws sts get-caller-identity
python3 tools/ami/build.py 0.2.0 --account YOUR_ACCOUNT_ID --output "$HOME/bt-ami-0.2.0-01"
```

Choose a new output directory per build. Run only the Python entry point.
The shell scripts upgrade and sanitize a disposable instance, including
deleting SSH keys. Never execute them on a workstation.

The builder needs STS GetCallerIdentity and EC2 DescribeImages, DescribeVpcs,
DescribeInstances, CreateSecurityGroup, AuthorizeSecurityGroupIngress,
DeleteSecurityGroup, CreateKeyPair, DeleteKeyPair, RunInstances, CreateTags,
StopInstances, CreateImage and TerminateInstances. Scope
permissions to the builder account, region and resources where possible.
No AWS credentials or instance role are passed to either instance.

EC2, public IPv4 and EBS charges apply. The script builds on c8g.medium,
reboots to verify the updated kernel, removes superseded kernel packages,
stops the sanitized machine via EC2, and launches the private image on
c8g.medium with a new key. Before and after reboot it checks SSH configuration,
the loopback listener, token permissions, Chromium launch, rejection of a bad
token and a one-request distributed run against a local HTTP fixture.
Before each test the script waits for 60 seconds of uptime and logs three
idle host memory samples (MemTotal minus MemAvailable in KiB), service
MemoryCurrent in bytes and root filesystem usage. With `--client`, it also
logs the service cgroup MemoryPeak after the browser flow. This includes
child processes and charged file cache. Compare like sizes and boot phases.
Only use a candidate with a PASS file and its matching ledger.json.

On normal exit and handled failures the script attempts to terminate both
instances, wait for termination and delete the temporary keys and security
group. Root volumes use delete-on-termination. The AMI and snapshot remain
private and billable even after a failed test. After cancellation or a failed
cleanup, reconcile ledger.json with EC2, including the exact run name for
ambiguous API responses. Check dependent resources before retiring any image.
Never delete a snapshot referenced by a listing.

## Retest without rebuilding

Pass the original build ledger and a matching local CLI executable. This launches
one fresh test instance, repeats the HTTP and reboot checks and exercises a
browser click through an SSH tunnel on each boot. The second tunnel direction
exposes only the test fixture on the instance loopback interface. Omit
`--client` for HTTP and Chromium startup checks alone.

```sh
python3 tools/ami/build.py 0.2.0 --account YOUR_ACCOUNT_ID \
  --retest "$HOME/bt-ami-0.2.0-01/ledger.json" --test-size t4g.medium \
  --client "$(command -v bt)" --output "$HOME/bt-ami-0.2.0-t4g-01"
```

## Test Studio pairing and direct WSS

Run the local pairing test with Python 3 and TLS 1.3. It checks that an
unrelated client certificate cannot retrieve the generator token.

```sh
cargo test --locked -p bt-studio local_pairing -- --ignored
```

For routine updates, publish a new compatible ARM64 version under the existing Marketplace
product. Keep the Studio pairing and WSS protocols compatible with deployed clients.
Studio and the live test select the newest available, non-deprecated Marketplace image
visible to the account by EC2 creation time. Check the published copy in us-east-1 with

```sh
aws ec2 describe-images --region us-east-1 --owners aws-marketplace \
  --filters Name=product-code,Values=dlxoh1sukqlblj7d37pav0g4e Name=architecture,Values=arm64 Name=state,Values=available \
  --query 'sort_by(Images,&CreationDate)[].[ImageId,Name,CreationDate]'
```

Before rollout, verify both sizes in a buyer account. If its IAM policy restricts
RunInstances to specific AMI ARNs, allow the new Marketplace copy first.
The test profile needs an active subscription to
[BreakTest Load Generator](https://aws.amazon.com/marketplace/pp/prodview-a3enwt46x4gtk)
and `aws-marketplace:SearchAgreements`. For an unreleased private candidate,
set `LISTING` to `None` locally and point `PRIVATE_AMI` at that candidate.
Restore Marketplace settings before shipping Studio.

Select a default VPC group with a single TCP 7357 rule from your
current public IPv4 (/32). Each invocation launches **one billable instance**,
checks rejection of an untrusted server, runs a synthetic sample over pinned
WSS and requests termination. Check EC2 after interruptions.

```sh
cargo build --locked -p bt-cli --bin bt
export BT_TEST_CLIENT="$PWD/target/debug/bt"
export BT_TEST_AWS_PROFILE=YOUR_PROFILE BT_TEST_GROUP=YOUR_GROUP_ID
for size in c8g.medium t4g.medium; do
  BT_TEST_SIZE="$size" cargo test --locked -p bt-studio live_wss -- --ignored --nocapture || break
done
```

## GitHub Actions

Configure a protected **marketplace-ami** environment with required reviewers
and restrict deployments to the trusted default branch. Set environment
variables `AMI_ACCOUNT_ID` and `AMI_BUILD_ROLE` (role ARN). Configure the
seller role for GitHub OIDC with audience `sts.amazonaws.com`, subject
`repo:Breaking-IT/breaktest:environment:marketplace-ami` and a session duration
of at least 90 minutes. Run **Build private ARM64 AMI** after the release
assets are published. The runner downloads the matching Linux x86_64 CLI for browser tests.
Download the ami-evidence artifact and retain the run log. Use the
`c8g/ledger.json` from the artifact as the build ledger for later tests.

## Connect to a candidate

Launch with an EC2 SSH key, require IMDSv2 and restrict TCP 22 to your client.
Keep 7357 closed. Each instance creates its own persistent bearer token.
Use a trusted client with the matching CLI and verify the host fingerprint.

```sh
ssh -i buyer.pem -N -L 127.0.0.1:7357:127.0.0.1:7357 ubuntu@HOST
# In another terminal, from your project
BT_LOAD_GENERATOR_TOKEN="$(ssh -i buyer.pem ubuntu@HOST sudo cat /var/lib/breaktest/token)" \
  bt run . --test smoke --lg 127.0.0.1:7357
```

Use a dedicated instance for trusted projects. See [distributed runs](../../docs/LOAD-GENERATORS.md).

## Marketplace handoff

The [Marketplace requirements](https://docs.aws.amazon.com/marketplace/latest/userguide/product-and-ami-policies.html)
require an unencrypted source snapshot in us-east-1. The builder rejects
encrypted snapshots and leaves account encryption settings alone.
Before seller submission, review the software and licenses, scan the final
image, test the SSH tunnel from a clean buyer client, verify browser sandboxing
and exercise browser workloads on t4g. Confirm supported sizes by region.
Search the seller catalog for an existing BreakTest product before creating
one. For a first listing, choose pricing, support terms, regions and permitted
instance types, then submit the verified AMI through the seller portal.
For subsequent releases, add a version to that product and track its review
and buyer visibility separately. The workflow makes no Marketplace writes.

## Offline checks

```sh
python3 -B -m unittest discover tools/ami
shellcheck tools/ami/*.sh
actionlint .github/workflows/ami.yml
```
