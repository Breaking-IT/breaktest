# System monitoring

Choose a test in **Run** and select **Set up monitoring → Add machine**.

1. Give the machine a stable logical name such as `checkout-api`. Choose **Linux over SSH** or **Spring Boot**.
2. Enter the destination and polling interval. Select **Controller (local)** or a load generator in **Collect via**. Supply credentials or reference an existing credential, then select **Discover metrics**.
3. Choose a preset and adjust the selection. For a Linux machine with many virtual interfaces, select **None** beside **Network interfaces**, search for the device and check it. Use **All** to follow every device, including new ones. Select **Save machine**.

Each machine is reusable throughout the project. Its checkbox in **Set up monitoring** saves the selection for the current test. Editing a machine changes it for every test that uses it. Existing configurations with multiple machines retain their grouping. The optional `selectedMachines` setting narrows a group for a specific test, for example `{"smoke":{"acceptance":["db-primary"]}}`.

During a run, **Live Metrics** shows workload, requests, transactions and errors. **Load Generators** shows network throughput, CPU and memory, plus result delivery for distributed runs. Open **System Monitoring** for the selected machines. Saved results and Compare have the same **System Monitoring** tab.

Charts group compatible metrics and show up to twelve lines apiece, with twelve charts per page. CPU, memory, chosen processes and network traffic come first. Use **Next** for the rest. Traffic charts pick a fitting unit from KiB/s to GiB/s and can switch to bits per second. Memory and disk space charts pick a unit from KiB to TiB. Filter by machine or search for a device. Choose a single metric to adjust its calculation or units for this view. Use the legend to isolate a line and drag to zoom. Request duration appears when the test recorded requests.

## Configure a project

Studio stores the selections in `monitoring.json` beside `breaktest.config.ts`. Check the file into version control if appropriate. Keep private keys, passwords and tokens out of this file. Only run projects whose target addresses you trust.

```json
{
  "configurations": {
    "acceptance": [
      {
        "id": "checkout-api",
        "source": "prometheus",
        "address": "https://app.example/actuator/prometheus",
        "credential": "app-read",
        "intervalSeconds": 5,
        "preset": "default",
        "include": ["pool_active_connections"],
        "exclude": ["process_cpu_usage"]
      },
      {
        "id": "db-primary",
        "source": "ssh",
        "address": "db.example",
        "credential": "db-read",
        "intervalSeconds": 5,
        "preset": "custom",
        "include": ["linux_cpu", "linux_memory", "linux_disk", "linux_network"],
        "devices": {"linux_network": ["ens18"], "linux_disk": ["sda"]}
      }
    ]
  },
  "tests": { "load": ["acceptance"], "soak": ["acceptance"] }
}
```

A test can select several configurations. BreakTest polls each matching target once per interval, irrespective of how many users or flows are running. Conflicting definitions with the same ID are skipped. The default interval is five seconds. Valid intervals range from one second to one hour.

- **Spring Boot** (`"source": "prometheus"` in `monitoring.json`) reads the application's `/actuator/prometheus` endpoint directly over HTTP or HTTPS. The application needs Spring Boot Actuator and `micrometer-registry-prometheus`, with the `prometheus` endpoint exposed. No Prometheus server is involved. Any other endpoint in the Prometheus text format, such as Node Exporter, works the same way. Use HTTPS for bearer tokens. Avoid embedded credentials, query strings and redirects. A load balancer that switches between processes can invalidate counter rates. Use a stable endpoint per instance. The collector uses process start time for restart detection when available.
- **Linux over SSH** uses OpenSSH on the collecting machine. It runs one fixed command per poll, which reads `/proc` and calls `df` for disk space. Nothing needs to be installed on the server. Use a host or `host:port`. A regular account needs no sudo privileges. See [Linux metrics](#linux-metrics) for the list. SSH uses strict host verification and no forwarding. Key authentication uses batch mode. It ignores per-host SSH configuration.
- **Selection** supports `default` for common Node Exporter CPU, memory, network and disk metrics alongside JVM, process and HTTP metrics, `custom` for the inclusion list alone and `all` for every supported metric within the limits. Discovery counts series for up to 8,192 distinct names. If a target exceeds the 1,024-series recording limit, use a custom selection and check the counts before running. Exclusions take precedence. SSH selection supports groups and exact device names. Omit a group from `devices` to include all its devices when the group is enabled. Each network interface and disk device has its own series. Avoid adding partitions, virtual devices and their backing devices together.

### Limits

A test can fail on the state of its servers. Add limits under **Limits for** the test in **Set up monitoring**, or in `monitoring.json`:

```json
"limits": {
  "load": [
    {"machine": "db-primary", "metric": "cpu", "lte": 80},
    {"machine": "db-primary", "metric": "diskSpace", "device": "/data", "statistic": "max", "lt": 95},
    {"machine": "checkout-api", "metric": "heap", "statistic": "max", "lte": 2048}
  ]
}
```

Each limit takes one of `lt`, `lte`, `gt` and `gte`. `statistic` is `avg` (the default), `min`, `p50`, `p75`, `p90`, `p95`, `p99` or `max`, over the whole run including ramp-up. All of them are calculated from the readings, one per polling interval. A P95 of 80% means that 95% of the readings were 80% or lower.

| `metric` | Meaning | Unit | `device` | Source |
|---|---|---|---|---|
| `cpu` | CPU utilization of the machine | % | | Linux, Spring Boot |
| `memory` | Memory in use, without what is available to programs | % | | Linux |
| `load` | 1 minute load average | | | Linux |
| `diskSpace` | Disk space used | % | Mount | Linux |
| `networkReceived`, `networkSent` | Network traffic | MiB/s | Interface | Linux |
| `processCpu` | CPU of a chosen process name, where 100% is one core | % | Process | Linux |
| `processMemory` | Resident memory of a chosen process name | MiB | Process | Linux |
| `appCpu` | CPU utilization of the application | % | | Spring Boot |
| `heap` | JVM heap in use | MiB | | Spring Boot |

These same metrics appear in reports and `bt results show`. Node Exporter and PerfMon metrics appear in Studio only.

- Without `device`, a limit applies to each recorded device by itself.
- A failed limit marks the run as failed and `bt run` exits with code 1, as with a failed threshold. The log names each verdict.
- A limit without any readings fails, because it proves nothing. So do an unknown machine, an unknown metric, an invalid limit and a `monitoring.json` that cannot be read.
- Limits of a machine that is not selected for the test are skipped.
- Studio shows the verdicts with the thresholds of the run. Trimming a run removes them, since they describe the whole run.

To choose limits from an earlier run, select **Suggest from a run…** in **Set up monitoring**, or open the **Servers** tab of the [threshold grid](TYPESCRIPT.md#end-of-run-thresholds) in the test editor. The grey suggestions come from what the run measured. Press Tab or Enter in a cell to accept one, or type your own limit. Visiting a cell changes nothing. **Headroom** sets how far it is above the measurement. For a percentage above 50%, the headroom is part of what is left until 100%. Select a server's name to collapse it.

**Evaluate thresholds…** on a saved run also checks limits on its servers. This changes only that run.

### Linux metrics

| Group | Name in `monitoring.json` | Contents |
|---|---|---|
| CPU | `linux_cpu` | Utilization and time per CPU mode |
| Memory | `linux_memory` | Total, available, free, cached and swap space |
| Network interfaces | `linux_network` | Bytes, packets, errors and drops per interface |
| Disk devices | `linux_disk` | Operations, sectors and time per device |
| Load average | `linux_load` | 1, 5 and 15 minute load, CPU cores, runnable and total tasks |
| Swap activity | `linux_paging` | Pages swapped in and out, major page faults and out-of-memory kills |
| Disk space | `linux_filesystem` | Percentage used, and used, available and total bytes per mount |
| TCP connections | `linux_tcp` | Established and TIME_WAIT connections, connections opened, segments, retransmits, failures, resets and listen queue overflows and drops |
| Processes | `linux_process` | CPU, resident memory, threads and count per process name |

The default preset includes every group except **Processes**. Older kernels lack some counters, such as out-of-memory kills. Those stay empty.

- **Processes** records only the names you choose in **Select metrics**, or list under `devices`, for example `"devices": {"linux_process": ["java", "postgres"]}`. Linux limits these names to 15 bytes. Processes with the same name are added together, so two `java` services cannot be told apart. A CPU value of 100% is one full core. Resident memory counts shared pages once per process, which overstates programs such as PostgreSQL.
- A chosen process that stops reads as zero memory, threads and count. On servers that hide other users' processes (`hidepid`), it also reads as zero unless the SSH account can see it.
- When a process of a group exits, its CPU time leaves the total. That interval shows a gap or a value that is too low.
- **Disk space** covers local filesystems. Network mounts are skipped because an unreachable one can block the poll. BusyBox systems cannot skip them, so `df` stops after two seconds there. Memory-backed, image and container layer mounts are left out.
- **TCP** values cover IPv4 and IPv6 for the SSH session's network namespace. Containers with their own network are not included.

## Import Windows Performance Monitor logs

Open a saved test in **Results → Monitoring → Import PerfMon…** and select one or more logs. The test can have existing monitoring data or none. No Windows account or connection to the recorded machine is needed.

- On any platform, choose a PerfMon CSV or tab-delimited TSV. UTF-8, BOM-marked UTF-16 and Windows-1252 are supported. Standard PDH timestamps use month/day/year with optional milliseconds.
- Studio and the CLI read binary `.blg` files locally in Rust on macOS, Linux and Windows. Sequential PDH v3 logs can contain single counters, multiple instances and whole performance objects with embedded counter names. For unsupported formats or counter types, export a CSV on Windows with `relog input.blg -f CSV -o output.csv`.
- BLG samples are sorted by timestamp before applying [Windows counter formulas](https://learn.microsoft.com/en-us/windows/win32/perfctrs/calculating-counter-values). The importer handles raw values, fractions, rates, timers, queue lengths, averages and elapsed time. Rates can use the sample immediately before the test. Missing baselines, counter resets and zero denominators leave gaps. Duplicate process instances receive suffixes such as `#1`. A changed process ID resets the baseline.
- If the importer reports recovered alignment, check the readings against an independent export. Recovery only attempts a small alignment loss in unused header padding and requires matching buffer headers, fragment order and footer timestamps and counts. These checks cannot verify every counter value. The source file stays unchanged.
- Text logs use the header's time-zone bias. BLG uses the difference between the UTC trace start and the first local event, rounded to the nearest minute. The recorded start and end are both included. Rows outside the run are discarded. A partial overlap retains its original position in the test. For a missing or incorrect offset use the CLI option `--utc-offset-minutes`. UTC+01 is 60 and UTC−08 is −480. A fixed offset applies to the whole file. Split recordings at daylight-saving transitions when necessary.
- The host and full counter path identify a series. Text logs contain precomputed percentages and rates. Missing or nonnumeric readings are skipped. The result stores readings, timestamps and metric descriptions in breaktest-db, including the host and instance names. The original log is not bundled.
- Repeating the same import skips identical samples. Conflicting values for one series at the same time, invalid timestamps or a file without overlap cancel the entire selection. The original result is preserved. The limits are 128 MiB per log, 4,096 distinct counters per import and two million matching numeric readings per import.
- Open **System Monitoring** in Compare to compare matching series across runs by elapsed time. Test A is solid and Test B is dashed, in the same color for each metric. Exporting a `.btresult` includes the imported data.

From the CLI, supply one file per command. Use the run ID from `bt results`.

```sh
bt results import-perfmon RUN_ID counters.blg ./performance
bt results import-perfmon RUN_ID counters.csv ./performance
bt results import-perfmon RUN_ID counters.tsv ./performance --utc-offset-minutes 60
```

### Checking SSH against Node Exporter

Point two logical targets at the same host, one via SSH and one at Node Exporter's `/metrics` endpoint. Use the same interval and compare the closest unique time pairs within half an interval. The Prometheus server's own `/metrics` describes the server process. BreakTest collects directly from exporters and does not run PromQL queries.

- Compare SSH memory total and available bytes with `node_memory_MemTotal_bytes` and `node_memory_MemAvailable_bytes`.
- Sum `node_cpu_seconds_total` by mode over all cores. For each source calculate `100 × (1 − Δ(idle + iowait) / Δtotal)` across the eight Linux CPU modes. The ratio works with either ticks or seconds. Skip gaps and counter resets.
- Match network counters by interface and direction. Compare disk counters by device, multiplying SSH sectors by 512 to obtain bytes. Compare changes over the same window. Sampling offsets can move a burst of activity into an adjacent interval.

## Credentials and CI

In **Connect**, choose an SSH authentication method. **Discover metrics** saves or replaces new credentials immediately, even if you cancel the wizard. **Save as** is the credential name. It defaults to the machine name followed by `-ssh`.

- **Username and password** uses SSH password authentication with one noninteractive prompt. The controller checks its known_hosts file. For a remote collector supply a verified known_hosts entry. The CLI passes the password to OpenSSH through a one-time askpass helper. To protect the account from lockouts, collection for that target ends for the rest of the run if the server rejects the password, or if two attempts end without an answer after the password was sent. Failures before sign-in, such as a refused connection, are retried.
- **Machine defaults (SSH keys)** is the default for new machines using **Controller (local)**. Enter the remote SSH username. OpenSSH uses its default keys or the controller’s SSH agent and checks the server against known_hosts. The server must already trust the matching public key. Password prompts and per-host SSH configuration are disabled. The `controller-ssh:` reference points to an approval under `~/.bt/monitoring-identities/` containing the username and destination settings only. No private key is copied.
- **Explicit private key** accepts the remote username, an unencrypted SSH private key and the verified server entry from known_hosts. Remote collectors support explicit keys or passwords. They cannot use their own default keys on a controller’s request. Keys and Spring Boot bearer tokens use the system credential store. On Linux, availability of the kernel keyring can depend on the login session.
- **Use saved SSH credential** reuses the named credential for the same project, host and collector. This is the default when editing a configured machine. To replace a missing credential, clear the checkbox, enter the new login and discover again. For Spring Boot, leave the bearer token blank to reuse the named credential.

For CI, mount a separate JSON file outside the project. Its entries use the same names as the project. Do not pass monitoring credentials to test flows. This example uses a controller identity already provisioned with the correct host key.

```json
{
  "app-read": {
    "address": "https://app.example/actuator/prometheus",
    "tokenFile": "/run/secrets/api-token"
  },
  "db-read": {
    "address": "db.example",
    "user": "monitor",
    "useLocalIdentity": true
  }
}
```

```sh
bt run ./performance --test load \
  --monitoring-secrets-file /run/secrets/monitoring.json \
  --export-result checkout.btresult
```

The option also works for distributed runs with `--lg`. Only the controller reads the file. With a supplied secrets file, missing entries do not fall back to the OS store. For password authentication specify `user` and `password` in the separate secrets file. For SSH key authentication specify `keyFile`, `user` and `knownHosts` containing the verified host key line. A collector using an explicit key temporarily writes that key and known hosts to private files for OpenSSH. Those files are removed when the poll ends. A run that ends during a poll stops it first. An abrupt process kill can leave temporary files behind.

## Remote collectors

By default the controller makes the connections. To delegate collection, set `via` to an agent ID on the target and in its credential. Use an individual token on each collector. Provision it as `BT_LOAD_GENERATOR_TOKEN` through the service manager. Use a TLS certificate valid for the collector's hostname. Restrict network access to trusted controllers.

```sh
bt monitoring-agent --id private-01 --listen 10.1.0.5:7357 \
  --cert /etc/bt/chain.pem --key /etc/bt/server.key
```

To collect on a machine that also generates load, use `bt load-generator --monitoring` with the same listener arguments. The monitoring-only process rejects load commands. Controller-initiated WSS is required for monitoring. Reverse connections and unverified TLS are unsupported. Each poll uses a separate connection and checks the advertised ID and capability. Its timestamp is recorded at the controller on receipt.

Studio lists known load generators in **Collect via**. It can reuse a verified direct outgoing WSS endpoint and token. For a separate agent select **Other monitoring agent…** and supply the agent ID, URL and token. Use **Override collector connection** to specify a private CA or alternate endpoint. In CI add a separate credential under `agent:private-01` with `url` (for example `wss://private-01.example:7357`) and `token`. For a private trust root supply the certificate as `caPem`. Remote SSH collection requires an explicit key or password and a verified host entry. Only the assigned target's credential goes to its collector.

## Interpretation and failure behavior

A gauge displays the current reading. For a counter, divide the change by the actual elapsed seconds. An increase from 1,200 to 1,350 in 10 seconds gives 15 per second. Matching sum and count series produce an interval mean when the denominator increases. A 30-second change over 150 requests gives 200 ms. CPU utilization excludes idle and I/O wait. Linux memory uses bytes. Raw disk sector counters retain their original units.

Open **Engine log** to see each connection attempt, the first successful poll and its stream count, and any subsequent failure or recovery. Identical failures are logged once until the state changes. A delayed credential lookup produces a warning after three seconds. Monitoring is best effort. A failed poll never changes the workload verdict, unless it leaves a [limit](#limits) without any readings. Collection errors produce warnings, gaps and retry delays. Expand **Partial coverage** to see events. Counter resets and gaps require another pair of readings. Compare pairs logical targets, labels, fields, kinds and units. A missing side shows no delta.

Limit the selection for long tests. The collector allows up to 64 targets, 1,024 selected streams per poll and 4,096 catalog streams per run. It limits each metrics response to 8 MiB. The live preview retains a rolling window of 16,384 rows per data table. Saved results query the full stored history for the selected streams. Readings are written to disk every 10 seconds, so a crash loses at most that much. When a run finishes, its monitoring files are merged into a few larger ones, which keeps charts quick to open after a long test.

## Storage and compatibility

The run directory contains a bounded breaktest-db dataset with dedicated tables for Prometheus and each Linux group, plus a shared catalog and events. Studio uses catalog bindings to read the numeric fields. A trimmed result keeps the catalog and clips samples and events to the retained time range.

For sealed runs, Studio can ask the database to bucket continuous Prometheus gauges. The overview keeps the last actual timestamp, mean, extrema and sample count per bucket. The first bucket includes time zero and its right edge. Each subsequent bucket includes its right edge. Raw samples remain available for zoom, detailed calculations and export.

The collector tracks the first and last timestamp, largest gap and count per stream. It saves an optional local index (`gauge-continuity-v1.json`) after sealing. Nulls, repeated or decreasing timestamps, gaps over 1.6 polling intervals, collection outages and missing or unreadable indexes trigger raw reads. Import and trimming rebuild the index from the rows. Existing runs need no conversion.

Studio requests an overview only for single-stream gauges in raw mode at whole-second widths of at least five polling intervals. Mixed selections, live charts and zoomed charts use raw reads. The reader also checks for at least 1,000 input rows, at least a fourfold estimated reduction and at most 100,000 output groups. See the [Studio benchmark](db-upgrade.md#sealed-gauge-overviews-in-studio).

Share the exported `.btresult` with a Studio build that supports monitoring. The archive includes a versioned stream of schema and table rows. Import recreates and seals the dataset without contacting the source. Older builds can reject the extra entry. Existing results without monitoring remain readable. Labels and logical target names are part of the shared result, so review their contents before sharing.

Collection requires the local results store. A native DB-only transfer, an external `--db-url` and `--no-db` do not carry the monitoring tables. [Reports](REPORTS.md) contain the main server metrics only. Automatic Kubernetes discovery and native collection on other operating systems are future work.
