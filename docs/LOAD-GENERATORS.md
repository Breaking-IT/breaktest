# Distributed runs in the CLI and Studio

One CLI or Studio controller can run a test on several machines, including its own
local engine. Each generator runs one test at a time. Use the same build of
`bt` and Studio on all machines. Studio checks the wire protocol and package
format and warns about different engine versions.

> **Upgrading from port 7358?** Listening generators now default to **7357**.
> Existing Studio endpoints keep their saved port. Check the generator console
> and edit the endpoint in **Run → Configure → Connections** if needed.
> To keep the old address, start the generator with `--listen 127.0.0.1:7358`
> or substitute its existing network interface.

## Run from the CLI

Set `BT_LOAD_GENERATOR_TOKEN` to the same secret in three terminals. Start
`bt load-generator --id A --listen 127.0.0.1:7357` and
`bt load-generator --id B --listen 127.0.0.1:7358` in separate terminals.
Check the addresses printed at startup. Listening generators try
7357 by default and can move to the next free port. In the third terminal,
replace `smoke` with a test in your project.

```sh
# Two external generators
bt run . --test smoke --lg 127.0.0.1,127.0.0.1:7358
# Include the controller's local engine
bt run . --test smoke --lg local --lg 127.0.0.1,127.0.0.1:7358
```

By default the CLI prints each generator's progress on every tick. To reduce CI log
volume, use `bt run . --test smoke --lg local,127.0.0.1 --progress-interval 30s`.
The controller prints one row per generator on its first tick at or after each
interval boundary. The minimum interval is `1s`. Status changes, errors and the
final summary still appear immediately. JSON events and stored results are unchanged.

For reverse connections, stop the listeners above. Start the first two
commands in separate terminals, then start the third. The generators retry
until the controller becomes available. The controller waits up to 60 seconds
for both incoming generators before starting. Any local or outgoing targets
specified with `--lg` are additional.

```sh
bt load-generator --id A --connect ws://127.0.0.1:7357
bt load-generator --id B --connect ws://127.0.0.1:7357
bt run . --test smoke --lg-listen=127.0.0.1:7357 --lg-wait 2 --lg-timeout 60s
```

Bare `--lg-listen` binds to loopback on port 7357 by default. Use
`--lg-listen=HOST:PORT` to change it. With `bt load-generator --connect`,
a bare host uses 7357 and a full URL without a port retains its standard
WebSocket port (80 for WS or 443 for WSS). The CLI controller always requires
its chosen port. If it is occupied, free it or change both ends of the connection.
Rejected or duplicate generator registrations are reported while the controller
keeps waiting for enough idle generators. With `--control`, sending `stop`
before startup cancels the wait without creating a run. The controller ignores
`pause` and `resume` until startup.

Use `wss://` or `--lg-tls` for encrypted outgoing connections and
`--lg-proxy` for an HTTP CONNECT proxy. Supply `--lg-cert` and `--lg-key`
for a TLS listener. Set `BT_CONTROLLER_TOKEN` on the controller to use a
separate incoming token. Connecting generators must use that token.

For weighted allocation, save this as `generators.json`, set `WORKER_KEY`
and run `bt run . --test smoke --lg-file generators.json`.

```json
{
  "generators": [
    {"url": "local", "weight": 0.25},
    {"url": "wss://worker.example.org", "id": "A", "weight": 0.75, "tokenEnv": "WORKER_KEY"}
  ],
  "assign": {"flows:0": ["A", "local"]}
}
```

The optional `assign` map pins flows by zero-based index. Use
`{"url":"incoming","id":"A"}` with `--lg-listen` to require a specific
incoming generator. Studio's **Run → Command line** copies the equivalent
inline `--lg-config` with weights, flow assignments and CSV settings.
Run it under the same user account so `--lg-studio` can read saved connection
settings. Close Studio first to free the port for incoming connections.
A copied command requires that exact listener address because existing
generators will keep dialing it. If the port is busy, the command exits
with an error.

### Workload overrides and compatibility

`--users` replaces each matching closed workload with one stage before the
controller divides its users by weight. Use `--workload NAME` to target one
workload. An explicit `--ramp-up` sets the new ramp. Otherwise, as in standalone
runs, the engine derives a single ramp from the original user start times
when there are multiple users and no scheduled stops. Omit both flags to
preserve the original stages and holds.

`--param-file` and `--param` supply runtime parameters to local and external
workers. Command-line values override the file. For a source project these
values also apply during configuration evaluation. For a prebuilt package
the configuration is already resolved. Use parameters only for non-secret data.

Generators advertise support for worker options, runtime parameters, live
scatter and browser flows. A version difference produces a warning in text
mode. Before creating a run, the controller checks each participating
generator for the capabilities the run needs. Upgrade any incompatible
generators or remove the unsupported options.

Use `--events` for JSON lines or `--report report.html` for an HTML report.
Incomplete runs return a nonzero exit code. Distributed runs require a local
project or package and a local controller database. Cloud publishing, remote
databases, disabling the database, streaming CSV output, data and secret
overrides, and browser endpoint, viewport, network and headed overrides are
unsupported. CSV input files in the project are split by default.

## Choose the generator listen address

`bt load-generator` now listens on **all IPv4 interfaces** (`0.0.0.0:7357`)
by default, including with `--no-auth`. To keep the previous local-only
behavior, use `bt load-generator --listen 127.0.0.1:7357`. To select one
network interface and a custom port, use its local IP, for example
`bt load-generator --listen 192.168.1.20:8000`.

Omitting the port selects 7357. If that port is busy, check the startup
message for the actual port. Connect from the controller using the
generator's reachable IP or hostname.

**With `--no-auth`, anyone who can reach the listener can run test packages.**
Use it only on an isolated network. For remote access, use a token and
[configure TLS](#connect-to-a-fleet).

## Try it on one machine

1. Run `bt load-generator --id worker-1 --listen 127.0.0.1` in a terminal. Leave the process
   running. It tries `127.0.0.1:7357` first and prints a fresh bearer token
   once to the console. The token changes on restart.
2. Open the project in Studio and choose **Run → + Add**. Enter a host or IP, optionally followed by a port. The default is 7357.
   Select **Use TLS** or paste a `wss://` URL to enable it. Choose **Generator token** under **Authentication**, paste the token and choose **Save and connect**.
   The dialog closes and Studio selects each generator for this test when it connects.
   Separate addresses with newlines, commas or semicolons. IPv4 blocks from
   `/29` through `/32` include all addresses, including both ends. For example,
   `192.0.2.4/30` adds four addresses. Repeated addresses reuse saved connections.
3. On **Run**, check that **worker-1** is selected. A green dot means connected,
   amber means busy, and a hollow dot means offline. Studio selects **local** by
   default and restores it if you clear the last generator. Deselect **local**
   to run only on **worker-1**. With only **local** selected, the test runs
   as an ordinary local run. **Configure → Flow settings** contains
   flow assignments, CSV options and **Preview allocation**.
4. Choose **Start test**. **Pause** holds the load schedule while active users
   continue working. Use **Resume** to advance the schedule or **Stop** to end
   the run. Choose **View results** to see the breakdown.

The process stays in the foreground so a terminal, service manager or
container can supervise it. Give each machine a unique, stable ID with up to
128 ASCII letters, digits, dots, underscores or dashes. By default a generator uses
the local IP of its first controller connection. Set an explicit ID for
multiple generators on one host or if addresses can change. The ID `local` is reserved for the controller. An optional location
groups several generators under one name. Use `--id` and `--location` or
`BT_LOAD_GENERATOR_ID` and `BT_LOAD_GENERATOR_LOCATION`.

In **Run**, locations start collapsed. Expand a location and use the gear
beside a generator to edit its location and connection settings. Edit weights directly in **Run**.
The location checkbox selects all available members or clears the entire group, including
offline selections. **Configure → Copy IPs** copies the distinct IPs of connected remote
generators, one per line, regardless of selection. The controller displays
the peer address it sees, which may be shared behind NAT. When the controller
dials through an HTTP proxy it uses the generator's reported address instead.

### Source IPs

Open the gear beside a connected generator in **Run**. Under **Source IPs**,
check an interface to select all its listed addresses, or check individual
addresses. Save the selection for this test. **Use default routing** clears it
and leaves the plan and operating system in control. For CLI runs, add
`"sourceIps": ["192.0.2.10", "192.0.2.11"]` to a generator in `--lg-file`
or `--lg-config`, using addresses assigned to that machine.

Each virtual user randomly chooses one selected address at creation and keeps
it for HTTP (including HTTP/3), WebSocket, SSE and UDP. A closed workload
with `newUserEachIteration: false` keeps the same user and IP across iterations.
The default creates a new user and makes a fresh choice on each iteration.
This overrides explicit source addresses in the flow and preserves UDP port
settings. Browser traffic and controller connections are unaffected. Choose
addresses that can reach every destination, including proxies. An IPv4 source
needs an IPv4 destination and the same applies to IPv6.

Use **Refresh IPs** after adding or removing addresses on a connected generator. IPv6 link-local addresses require
a scope and are omitted. Expand or collapse an interface by clicking its name.
When the generator reports an address is gone, Studio deselects it. The
worker also checks at startup. If no selected addresses remain, the plan
and operating system control routing again.
The OS routes packets from the bound IP. NAT or a proxy may change the IP
seen by the destination.

#### Standalone runs and platform integration

When a platform schedules workers itself, run discovery and the test in
the same network namespace. A container sees the addresses assigned to
it. A host address is usable only if the worker can bind it.

```sh
bt network list --json
```

This returns one JSON object. The keys under `interfaces` are device names.

```json
{"interfaces":{"eth0":["192.0.2.10","192.0.2.11"],"lo":["127.0.0.1","::1"]}}
```

Pass a comma-separated list or repeat `--source-ip`. Both forms accept
IPv4 and IPv6 literals. Duplicate entries count once. For example, to run
a local worker with no controller and require both addresses, use

```sh
bt run . --test smoke --source-ip 192.0.2.10,192.0.2.11 --strict-source-ips --events
```

With `--events` or `--format json`, a configured worker emits a `sourceIps`
JSON line before running the test. For example, if the second address
has disappeared, the above command reports

```json
{"type":"sourceIps","accepted":["192.0.2.10"],"rejected":["192.0.2.11"],"strict":true}
```

- **Strict** exits unsuccessfully before load starts if any selected address
  is unavailable. The accepted list describes available addresses even on
  failure. Check the process exit code. This check covers local assignment,
  not destination reachability or NAT.
- **Default** uses the accepted list and falls back to normal routing when
  that list is empty. Omitting source IPs leaves normal routing unchanged
  and emits no `sourceIps` event. Malformed IP literals always fail parsing.
- **Distributed CLI** uses each generator's `sourceIps` in `--lg-file` or
  `--lg-config`. Add `--strict-source-ips` to enforce all configured lists.
  The controller checks advertised addresses and each worker checks again
  at startup. Events identify the `generator`. Strict mode requires agents
  that support the check. Generators without a list keep normal routing.
- **Capability discovery** reads `["x-breaktest"].capabilities.network`
  from `bt schema`. Check `list`, `sourceIps` and `strictSourceIps` before
  using these features with an unknown CLI version.

#### Temporary static addresses on macOS and Linux

In **Source IPs → Set up temporary IPv4 addresses**, select the existing
interface, starting address and count (1–1024). Reserve the entire range
for this machine outside the DHCP pool. The helper checks the local
interface subnet, network and broadcast boundaries, and local address
conflicts. It cannot detect other machines using those addresses.

Studio generates a command to run in a terminal on the generator. Keep
the agent running as its regular user. To preview the range without
making changes, omit `sudo` and `--apply`. For example, on a Mac with
an existing address in 192.0.2.0/24 on en0, use

```sh
bt network-helper --interface en0 --start 192.0.2.50 --count 10
sudo bt network-helper --interface en0 --start 192.0.2.50 --count 10 --apply
```

The helper adds /32 aliases using macOS `ifconfig` or Linux `ip` (iproute2).
It does not create virtual devices or request DHCP leases. Keep the helper
running, click **Refresh IPs**, choose **Select range**, and save. After
the test, press Ctrl-C in that terminal to remove the aliases. Refresh
again to drop the removed addresses from your selection.

If adding an address fails, the helper attempts to remove the addresses
it already added. A forced kill or crash can leave aliases behind. Inspect
the interface before retrying and remove only aliases belonging to that run.

## Launch AWS Marketplace generators from Studio

Use **Run → Cloud** with the [BreakTest Load Generator](https://aws.amazon.com/marketplace/pp/prodview-a3enwt46x4gtk)
in your chosen AWS region. Launches incur EC2, public IPv4, storage and data charges.
Use a trusted account with access to the AMI and a default VPC with public
subnets and an internet gateway. Enable the region in your account and allow EC2 access there.

Studio estimates the fleet cost in USD per hour before launch. The estimate uses the selected region’s Linux On-Demand
rates, one public IPv4
($0.005/hour) and 8 GiB gp3 ($0.08/GiB-month divided over 730 hours).
Storage uses the same reference rate in every region. Check [EC2](https://aws.amazon.com/ec2/pricing/on-demand/),
[VPC](https://aws.amazon.com/vpc/pricing/) and [EBS](https://aws.amazon.com/ebs/pricing/)
for current rates. Transfer, taxes, extra CPU credits and discounts can change the bill.

Studio checks the selected account's direct
purchase agreement with `aws-marketplace:SearchAgreements`. If needed,
choose **Open AWS Marketplace** and accept the terms in that same account,
or **Copy link for admin**. Return and choose **Check again** after activation.
Studio never accepts agreements. The listed software rate adds $1.99 per running
generator-hour for either size. Organization grants without a direct agreement
are not detected.

Publish compatible updates as versions of the same Marketplace product.
Studio uses EC2 DescribeImages with the AWS Marketplace owner and BreakTest product
code. It chooses the newest available, non-deprecated ARM64 image visible to the
account by creation time. If it changes between review and launch, Studio updates
the ID on the review screen and waits for you to launch again. Existing instances keep their image.
IAM policies that list specific image ARNs must allow each new Marketplace copy.
See the [AMI release guide](../tools/ami/README.md) for buyer verification.
Private development builds can explicitly set `LISTING` to `None`.

### Prepare AWS

Choose **Documentation** in **Run → Cloud** for the full setup guide. It opens in a separate window
and has the IAM policy and a request for your AWS administrator, ready to copy.

- **Your AWS administrator, once per account:** gives you access with that policy, preferably as an
  IAM Identity Center permission set. They also subscribe the account to the Marketplace listing and check the
  region, default VPC and EC2 quota.
- **You, on the Studio computer:** install [AWS CLI v2](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html),
  restart Studio and sign in:

```bash
aws configure sso --profile breaktest
aws sts get-caller-identity --profile breaktest
```

The second command should show the right account ID. With an access key pair, use
`aws configure --profile breaktest` instead of the first command. When an SSO session expires, run
`aws sso login --profile breaktest`.

The policy allows launching only c8g.medium and t4g.medium machines named `BreakTest Studio`, and
terminating only machines with that name. **Create for my IP** needs an optional extra part, because
AWS cannot limit it to Studio's own security groups. Without it, use a group your administrator created.
The policy itself is in [aws-policy.ts](../apps/studio/src/lib/aws-policy.ts).

### Launch

1. Select your local **AWS profile**. Studio lists profiles with `aws configure list-profiles`.
   Choose **Refresh profiles** if yours is missing.
   Studio checks for a named SSO session or a legacy SSO start URL to tailor its help.
   Select a region from the menu or map. Use the wheel to zoom around the pointer,
   or use **+** and **−** and drag the map. **Reset** keeps your region selection.
   Studio lists mapped regions with C8g support and remembers the last successful selection.
   Each launch uses one region. Repeat the wizard to add a second location.
   Choose **Test connection** to see the account ID and principal ARN from
   `aws sts get-caller-identity`. This checks AWS authentication without
   creating resources. With an active subscription Studio also checks AMI visibility.
   It cannot check launch permissions: a missing one only shows when you launch. Choose **Continue** to move to Generators. Studio tests
   the connection automatically if you have not checked it yet.
2. Studio uses the Marketplace ARM64 AMI displayed in Cloud. Choose **c8g.medium** for general workloads or
   **t4g.medium** for browser tests. Enter a positive whole number of load
   generators. Studio requests the exact count in one EC2 launch. Capacity
   and account quotas apply, and AWS charges for each instance.
3. Choose a **Security group** by name and ID from the default VPC. Studio
   disables groups that fail its TCP 7357 check. Confirm the rule covers
   your current public IPv4 address. **Create for my IP** looks it up via
   checkip.amazonaws.com and selects a new reusable group restricted to that
   address (/32). If your IP changes, update the rule and choose **Refresh groups**.
   If listing fails, you can enter the group ID manually. Remove unused
   groups in EC2. Studio needs no inbound port on the controller.
4. Choose **Review launch** and verify the account, region, machine count and
   security group. Choose **Launch** for the displayed count. For each instance Studio waits
   up to three minutes for a public IP,
   TLS pairing and authenticated WSS connection. Follow each connection in **Startup**.
   Choose **Finish** when connected, or **Continue in background** to see
   pending machines on Run. They become selectable as each connects. A machine that
   comes online during a run connects right away and can take part in the next run.
   Select the AWS location to use all available generators there, or expand
   the group to select individual machines. **Refresh** retries disconnected endpoints without
   dropping healthy connections or launching replacements.
5. **Stop test** stops the workload and leaves the machines running. Use
   **Cloud → Terminate** for one machine or **Terminate all** for every EC2
   instance launched in the current Studio session, including earlier batches
   and machines still starting. Confirm once. If a termination fails, that
   instance stays in the list for retry. Local and manually added generators
   are unaffected. When you close Studio with machines left, it asks whether to
   terminate them, leave them running or stay open. Quitting from the Dock, logging out
   or a crash skips that question. Closing Studio ends the local session and loses its temporary pairing
   keys. It leaves EC2 running. The instance startup script schedules shutdown
   after two hours, with EC2 configured to terminate on shutdown. The Run page warns when the
   test lasts longer than a selected machine has left. Startup
   failure or a reboot can prevent that timer from firing. Check EC2 in
   each launch region for instances named `BreakTest Studio` after any interruption.

Studio checks for a single inbound rule allowing TCP 7357 from the controller’s
current public IPv4 (/32). Each launch includes only Studio’s public pairing
certificate in user data. The instance generates its own TLS key and token.
Studio trusts the first certificate it receives at the EC2-reported address
and pins it for this session. This first connection relies on the network
path to that address. The instance requires Studio’s client certificate
before releasing the token over TLS. After pairing, the generator takes over
port 7357 for direct WSS. Studio launches without an EC2 SSH key.

The AWS CLI manages AWS credentials. Studio remembers the
last local profile and saves group IDs locally per profile, AWS
account, region and VPC. It restores a group only if it still appears and
passes the rule check. Studio excludes keys and tokens from saved settings. Use **Configure → Copy IPs**
for public IPs.

## Connect to a fleet

By default **the controller opens the connection**. Bind to a reachable
interface and supply a certificate and private key in PEM format for WSS.
Inject the same secret as `BT_LOAD_GENERATOR_TOKEN` on each machine through
your service manager or container secret settings.

```sh
bt load-generator --id ams-01 --location Amsterdam \
  --listen 0.0.0.0:7357 --cert /certs/chain.pem --key /certs/key.pem
```

In Studio set **Shared token** once. Add a URL such as
`wss://ams-01.example.net:7357` for each machine, select **Shared token**
and save. To use different tokens per endpoint, clear that checkbox.
A fixed token can also be supplied with `--token`. Command arguments can be
visible in process listings and shell history.

**Only allow trusted controllers to reach a generator.** A controller can
supply executable test scripts and generate traffic from the machine. Run the
generator under a restricted account. Restrict its network access and keep
unrelated secrets out of its environment. With `--no-auth`, anyone who can
reach the listening socket can run tests. Use that option only in an isolated
environment, with the token environment variable unset and **No authentication** selected in Studio.

## Connect from behind a firewall

In **Run → Configure → Connections**, enable **Accept generators connecting to this
controller**. Choose a reachable listen address (the initial value is
`127.0.0.1:7357`). Set PEM paths on the controller for WSS. Use **Generate
new token** or set a token, then choose **Save and connect**.

Under **Start a load generator**, pick Bash / Zsh or PowerShell and select
**Copy command**. Run it on the generator. Studio includes the active port,
WS or WSS scheme and token, even when the preview masks the token. If the
controller listens on all interfaces, check the suggested hostname and edit it
to a name or IP reachable from the generator. With WSS use a name covered by
the certificate. Save any listener changes before copying a new command.

The command includes a secret that may appear in shell history or the process
list. For a service, provision `BT_LOAD_GENERATOR_TOKEN` separately and omit
`--token`. For example, a generator behind an HTTP proxy can run

```sh
bt load-generator --id private-02 --location Dublin \
  --connect wss://controller.example.net:7357 \
  --proxy http://proxy.example.net:3128
```

With `--connect` the generator only dials out. No listening port opens.
Studio and listening generators default to port `7357`.
If the default port is busy, each tries successive ports on the same interface.
The CLI controller always uses a fixed port for reverse connections.
A different configured port stays fixed. The console prints the bound address.
Studio shows the active controller address under **Incoming connections** and
the listening address for each connected generator that accepts connections.
Use the active port in the connecting peer's URL. The saved preference stays
unchanged, so the active port can change after a restart.
All inbound generators use the controller's single token. To rotate it,
save a replacement while idle and update the connecting machines.

The dialing side can use an HTTP CONNECT proxy for either WS or WSS.
Set **HTTP proxy** on a Studio endpoint or use `--proxy` or
`BT_LOAD_GENERATOR_PROXY` on a dialing generator. Optional Basic credentials
use the form `http://user:password@host:port`. These settings affect only
the controller connection. Test traffic follows the project's profiles.

Use WSS with certificate verification on shared networks. WS transmits
tokens, packages and results in clear text. **Ignore certificate errors**
in Studio or `--insecure` on a dialing generator disables peer verification
for that connection and permits impersonation. Both directions negotiate
WebSocket per-message compression.

Studio saves controller endpoints, tokens and proxy settings in
`~/.bt/load-generators.json` in the user's home directory. This file contains
plaintext credentials. Protect it like any other secret file. Studio keeps
the per-project, per-test allocation in its local settings. Neither belongs
in source control.

## Choose where work runs

- **Run** groups generators by location and shows how many are selected in
  each group. The globe indicates HTTP support and the browser window indicates
  browser support. Hover over either icon for its label. Generators without
  a location appear under **Unassigned**.
- Use the gear beside a generator and edit **Location** to override a
  generator's reported location for this test. Clear the override to use
  the reported location. **Load share** updates as you edit the weights.
  It uses all selected generators across locations. Each flow shows its
  own percentages for the generators assigned to that flow.
- Weights are positive and may be fractional. For 100 users, weights of
  1.5 and 0.5 give 75 and 25. Adding a third generator at 0.5 gives 60, 20
  and 20. Whole users use largest remainders. Rates and ramps use proportional
  shares. A generator receiving no work for a flow skips it. Only generators
  running workloads share the test's `maxUsers` cap. A generator assigned
  exclusively to setup or teardown takes no workload slots.
- `maxIterations` is one total per flow entry. The controller splits it into whole
  shares before the run, using scheduled user slots for closed workloads and rate
  weights for open workloads. Faster users on the same generator can take more
  iterations. Unused shares stay on their assigned generator, including after a disconnect.
- In **Configure → Flow settings**, select **Choose** beside a flow to search by IP or name, filter by location and assign matching generators. **Reset to default** restores automatic assignment. This includes repeated flows and test-level setup and teardown.
  Automatic lifecycle entries run once on the first eligible generator.
  Explicit lifecycle entries execute once on each selected machine. Per-user
  hooks stay with their user. Sequential steps wait at the controller until
  all remaining participants have finished the previous step.
- For browser flows, run `bt browser install` and `bt browser status` on the
  chosen hosts before starting their generator. Automatic assignment skips
  HTTP-only machines for those flows. Check version, operating system, CPU
  capacity, memory and browser availability in the management dialog.
- Each packaged CSV defaults to **Split** on and **Shuffle** off. Studio keeps saved choices for each file. With
  both off, each consumer receives an exact copy. Shuffle runs once before
  weighted partitioning. Split assigns each data row to one consumer and keeps
  headers. Files referenced through profiles use the union of their consumers.
  For assets accessed dynamically, the planner assumes all participating
  generators. Inspect **Preview allocation** before starting. Refresh assignments
  after editing a test and recheck explicit selections after reordering flows.
- Every assigned package must include its data files and fit within 128 MiB.
  The controller transfers it in chunks up to 512 KiB. The generator verifies
  its digest and uses a private temporary directory. Normal completion, stop,
  and graceful daemon termination clean it up. A forced kill or machine crash
  can leave temporary files for the operating system to reclaim.

## Results and interruption

Generators write engine messages to the console and forward batches to the
controller. They do not create local result databases, CSV results, summaries
or reports. The controller stores one run in the project's `results/` directory.
The existing database location column carries the generator ID. Run metadata
maps each ID to its display location and hardware. Results and the HTML report
can filter the generator statistics table by ID or location. Request charts and
thresholds use pooled observations. For percentile thresholds, each generator sends counts
of successful timings by millisecond. Upgrade the controller and generators together.
A test with thresholds or `maxIterations` is refused before it starts when a generator's `bt` is too old for them. See [reports](REPORTS.md) for export commands.

Studio shows startup progress through script compilation, data preparation,
packaging, generator readiness and the first metric. The controller builds the
packages one at a time, then uploads them in parallel over separate WebSocket
connections. A slow upload can delay the start of the test because the controller
waits for all assigned generators to be ready.

During a run the time axis
advances independently of WebSocket delivery. Late readings fill their original
intervals. Each participating generator reports process CPU, resident memory,
managed browser usage when available, and bytes sent and received by the test.
These appear by generator ID in the live charts, saved results and HTML report.
Process CPU percentages can be normalized to each generator's own CPU capacity.
**Host CPU usage** shows total activity across all CPUs, split into user and
system (kernel) time. This includes other applications. Generators sharing a
machine observe the same host, so don't add their readings together. On Linux
the chart uses the CPU counters visible in `/proc/stat`, which can cover the
entire host even when the generator has a container CPU limit. Network
throughput measures workload traffic only. Use the updated CLI on each
generator to receive live resource samples. Open **View results** after the
run for pooled percentiles and individual request samples.

Opening a live scatter chart subscribes local and external generators to just
the selected series. They send new samples about every 40 ms. Switching series
replaces that subscription. Closing the chart stops it. If a link drops, the
generator stops streaming and resumes the current selection on reconnect.

Studio also reads the controller database every 500 ms while the chart is open
for earlier samples and generators running older builds. Network delay and
backpressure can slow or skip live previews without changing stored results.

During a distributed run, open **Delivery** beside the current stage to
compare generators. When any writer reaches 50% of its limit, Studio shows
the fullest queue and the total queued across active generators on Run.
At 80%, consider stopping the test while there is still space for results
from in-flight work. The queue includes buffered and in-flight data. Pending batches count
writer lanes waiting for a batch reply. Last ack measures elapsed time from
the first send of that batch until the reply, including timeouts. Retries
count repeated database requests. Reconnects count successful reattachments
during this run.

WebSocket rates measure compressed traffic at the controller, including
framing and control messages but excluding TCP and TLS overhead. Local workers
use an internal channel and have no WebSocket rates. These readings are
separate from traffic to the system under test. Live snapshots are best
effort, about once per second. The run summary retains the last readings,
the highest observed queue size per generator and any reported worker failure.
A fast spike can exceed the sampled peak.

A script error counts toward the failed test outcome. A worker that finishes
and reports script errors still contributes its results and remains present
in the report. An interrupted or missing worker can make the run incomplete.

The dialing side reconnects automatically. A generator using `--connect`
retries indefinitely, even when started before the controller. Connection
attempts time out after three seconds. The retry delay doubles from 250 ms
to a maximum of five seconds. The generator logs one warning per outage.
During a run a disconnected
generator retains its assignment for 30 seconds from connection loss detection.
It keeps running unless paused. New workers negotiate native database
batches and up to four independent writer lanes per generator, with one
unacknowledged request per lane. Older peers default to one lane. The
controller acknowledges writes independently and avoids replaying committed
batches when reconnecting. An acknowledgment timeout keeps the same request
ID for that batch. Only the latest outstanding request per lane is replayed.
Updated peers use 64 KiB fragments for transfers and allow heartbeats between
fragments. Older peers retain 512 KiB fragments.

All lanes share a bounded in-memory queue. Each generator uses the same queue limit as
a standalone run (1 GiB by default, allocated on demand). Set `BT_DB_QUEUE_MB`
on the generator before starting it to change the limit. Use an optimized
`bt` build on the controller and generators for high-throughput tests.
After reconnection the generator retries unacknowledged data and applies the
current control state. A full writer queue stops the worker and Studio reports
the generator ID and queue limit.
A graceful stop allows connected generators to run test-level teardown and
flush their results. Studio shows how many generators are still finishing
and the last reported backlog for those generators. Once their writes settle,
Studio saves results and calculates the summary. Terminating EC2 instances
during the flush can discard queued data. The 30-second deadline applies only
to disconnections.
After that deadline, the generator stops and cleans up. The controller marks the
run incomplete and keeps surviving generators at their original shares. It
does not transfer users or CSV rows. If a required sequential step loses every
participant, the sequence stops. Inspect the lost IDs before interpreting
partial counts. Keep Studio open throughout a run.

For development, build with `cargo build --locked -p bt-cli` and run
`python3 tools/test_load_generators.py -v`. The harness uses temporary projects
and loopback HTTP servers. Set `BT_TEST_BIN` to select another executable.

## Verification for the initial implementation

| Check | Observed result |
| --- | --- |
| macOS arm64 | All 13 loopback integration tests passed, including mixed HTTP and Chromium flows. |
| Linux arm64 container | 12 passed. The browser case skipped because the image lacked Chromium. The CLI reported the configured 1.5 CPUs and 2 GiB. |
| Windows | No native test host was available. |
| Rust | 724 tests passed and 2 were ignored across the CLI, engine, reports, results and database writer. Formatting and Clippy passed for the affected packages. |
| Studio | 827 tests passed. Type checking and the production build passed. Chromium exercised Run, allocation preview and a 12-request run with the real controller through a substitute desktop bridge. A subsequent packaged macOS Studio check verified pause, resume, stop, and live and saved resource charts with three generators and 12 users. |
| Results | Import, export, catalog, statistics and dashboard checks passed in both directions with the installed 0.1.8 CLI. The HTML report showed 12 requests and 0 errors for the selected generator. |
| Recovery | Disconnect and replay produced exactly 140 requests. Terminating the controller during a separate test stopped its worker and removed its temporary package in 30.2 seconds. No files appeared in the generator's isolated home directory. |

### Loopback measurement

A debug build ran the integration fixture's `replay` test on macOS with four
users, 35 iterations and a 100 ms delay per iteration. Standalone recorded 140
requests in 3.87 s (36.1/s). Two generators at weights 1.5 and 0.5 recorded
140 in 3.95 s (35.5/s), including dispatch and finalization. The controller
used about 0.06 CPU seconds and peaked at 51.5 MiB sampled RSS. In a separate
control run both workers acknowledged pause within 1.24 ms on loopback.
Acknowledgment measures command delivery and does not imply that in-flight
requests have finished.

The two HTTP CONNECT tunnels carried 43,149 bytes outbound from the controller
and 10,938 inbound during the run, excluding connection setup. The 14 ingest
messages measured 12,611 bytes before WebSocket compression and 7,569 after,
including metadata and the database batches. This measurement used one writer lane
per worker. The writer's queue-full test passed. Actual queue high-water
usage, sustained saturation, WAN throughput and fleet-scale memory consumption
remain unmeasured. These figures describe a single small functional check.
