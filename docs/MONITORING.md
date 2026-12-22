# System monitoring

Use **Run → Configure monitoring…** in Studio. Choose a test, create a named configuration and add a target. Give it a stable logical name such as `checkout-api`. Select **Discover metrics** to test access and change the default selection. Save the configuration. Other tests can select it using the same dialog.

Choose **Monitoring** in a live run, a saved result or Compare. Filter by target or metric, choose a calculation and move the elapsed-time cursor to line up the measurements with request duration. **Latest** follows the latest reading. Changes to calculations and display units apply to the current view. The recorded values stay unchanged.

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
        "include": ["linux_cpu", "linux_memory", "linux_disk", "linux_network"]
      }
    ]
  },
  "tests": { "load": ["acceptance"], "soak": ["acceptance"] }
}
```

A test can select several configurations. BreakTest polls each matching target once per interval, irrespective of how many users or flows are running. Conflicting definitions with the same ID are skipped. The default interval is five seconds. Valid intervals range from one second to one hour.

- **Prometheus** reads a direct HTTP or HTTPS text endpoint. Use HTTPS for bearer tokens. Avoid embedded credentials, query strings and redirects. A load balancer that switches between processes can invalidate counter rates. Use a stable endpoint per instance. The collector uses process start time for restart detection when available.
- **Linux over SSH** uses OpenSSH on the collecting machine. It reads boot identity, CPU, memory, interface and disk counters from `/proc` with a fixed command. Use a host or `host:port`. A regular account that can read these files needs no sudo privileges. SSH uses batch mode, strict host verification and no forwarding. It ignores per-host SSH configuration.
- **Selection** supports `default` for common Node Exporter CPU, memory, network and disk metrics alongside JVM, process and HTTP metrics, `custom` for the inclusion list alone and `all` for every supported metric within the limits. Discovery counts series for up to 8,192 distinct names. If a target exceeds the 1,024-series recording limit, use a custom selection and check the counts before running. Exclusions take precedence. SSH selection is by metric group. Each network interface and disk device has its own series. Avoid adding partitions, virtual devices and their backing devices together.

## Import Windows Performance Monitor logs

Open a saved test in **Results → Monitoring → Import PerfMon…** and select one or more logs. The test can have existing monitoring data or none. No Windows account or connection to the recorded machine is needed.

- On any platform, choose a PerfMon CSV or tab-delimited TSV. UTF-8, BOM-marked UTF-16 and Windows-1252 are supported. Standard PDH timestamps use month/day/year with optional milliseconds.
- Studio and the CLI read binary `.blg` files locally in Rust on macOS, Linux and Windows. Sequential PDH v3 logs can contain single counters, multiple instances and whole performance objects with embedded counter names. For unsupported formats or counter types, export a CSV on Windows with `relog input.blg -f CSV -o output.csv`.
- BLG samples are sorted by timestamp before applying [Windows counter formulas](https://learn.microsoft.com/en-us/windows/win32/perfctrs/calculating-counter-values). The importer handles raw values, fractions, rates, timers, queue lengths, averages and elapsed time. Rates can use the sample immediately before the test. Missing baselines, counter resets and zero denominators leave gaps. Duplicate process instances receive suffixes such as `#1`. A changed process ID resets the baseline.
- If the importer reports recovered alignment, check the readings against an independent export. Recovery only attempts a small alignment loss in unused header padding and requires matching buffer headers, fragment order and footer timestamps and counts. These checks cannot verify every counter value. The source file stays unchanged.
- Text logs use the header's time-zone bias. BLG uses the difference between the UTC trace start and the first local event, rounded to the nearest minute. The recorded start and end are both included. Rows outside the run are discarded. A partial overlap retains its original position in the test. In **PerfMon time alignment**, enter the actual UTC offset of the recording in minutes if the header is missing or incorrect. UTC+01 is 60 and UTC−08 is −480. A fixed offset applies to the whole file. Split recordings at daylight-saving transitions when necessary.
- The host and full counter path identify a series. Text logs contain precomputed percentages and rates. Missing or nonnumeric readings are skipped. The result stores readings, timestamps and metric descriptions in breaktest-db, including the host and instance names. The original log is not bundled.
- Repeating the same import skips identical samples. Conflicting values for one series at the same time, invalid timestamps or a file without overlap cancel the entire selection. The original result is preserved. The limits are 128 MiB per log, 4,096 distinct counters per import and two million matching numeric readings per import.
- Open **Compare → Monitoring** to compare matching series across runs by elapsed time. Exporting a `.btresult` includes the imported data.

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

In Studio, name a credential and expand **Manage**. The system credential store binds the entry to the project path and reference. The configured destination and collector must match. Changing either requires updating the credential. Linux uses the kernel keyring, so availability can depend on the login session. Store an unencrypted SSH key and a verified known_hosts line or select **Use controller SSH identity and known hosts** for local collection. The second option uses the controller's existing OpenSSH keys or SSH agent without copying them. The agent cannot request that mode for remote polls.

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

With a supplied secrets file, missing entries do not fall back to the OS store. For SSH key authentication specify `keyFile`, `user` and `knownHosts` containing the verified host key line. A collector using an explicit key temporarily writes that key and known hosts to private files for OpenSSH. Those files are removed when the poll ends. An abrupt process kill can leave temporary files behind.

## Remote collectors

By default the controller makes the connections. To delegate collection, set `via` to an agent ID on the target and in its credential. Use an individual token on each collector. Provision it as `BT_LOAD_GENERATOR_TOKEN` through the service manager. Use a TLS certificate valid for the collector's hostname. Restrict network access to trusted controllers.

```sh
bt monitoring-agent --id private-01 --listen 10.1.0.5:7358 \
  --cert /etc/bt/chain.pem --key /etc/bt/server.key
```

To collect on a machine that also generates load, use `bt load-generator --monitoring` with the same listener arguments. The monitoring-only process rejects load commands. Controller-initiated WSS is required for monitoring. Reverse connections and unverified TLS are unsupported. Each poll uses a separate connection and checks the advertised ID and capability. Its timestamp is recorded at the controller on receipt.

In Studio, supply the collector URL and token under **Connection**. In CI add a separate credential under `agent:private-01` with `url` (for example `wss://private-01.example:7358`) and `token`. For a private trust root supply the certificate as `caPem`. Remote SSH collection requires an explicit key and verified host entry. Only the assigned target's credential goes to its collector.

## Interpretation and failure behavior

A gauge displays the current reading. For a counter, divide the change by the actual elapsed seconds. An increase from 1,200 to 1,350 in 10 seconds gives 15 per second. Matching sum and count series produce an interval mean when the denominator increases. A 30-second change over 150 requests gives 200 ms. CPU utilization excludes idle and I/O wait. Linux memory uses bytes. Raw disk sector counters retain their original units.

Monitoring is best effort. A failed poll never changes the workload verdict. Collection errors produce warnings, gaps and retry delays. Expand **Partial coverage** to see events. Counter resets and gaps require another pair of readings. Compare pairs logical targets, labels, fields, kinds and units. A missing side shows no delta.

Limit the selection for long tests. The collector allows up to 64 targets, 1,024 selected streams per poll and 4,096 catalog streams per run. It limits each Prometheus response to 8 MiB. The live preview retains a rolling window of 16,384 rows per data table. Saved results query the full stored history for the selected streams.

## Storage and compatibility

The run directory contains a bounded breaktest-db dataset with dedicated Prometheus, Linux CPU, memory, network and disk tables, plus a shared catalog and events. Studio uses catalog bindings to read the numeric fields. A trimmed result keeps the catalog and clips samples and events to the retained time range.

Share the exported `.btresult` with a Studio build that supports monitoring. The archive includes a versioned stream of schema and table rows. Import recreates and seals the dataset without contacting the source. Older builds can reject the extra entry. Existing results without monitoring remain readable. Labels and logical target names are part of the shared result, so review their contents before sharing.

Collection requires the local results store. A native DB-only transfer, an external `--db-url`, `--no-db` and a standalone HTML report do not carry the monitoring tables. Automatic Kubernetes discovery and native collection on other operating systems are future work.
