# BreakTest Cloud from a runner

Use the regular `bt` binary in a customer image or on a workstation. Load comes
from that machine. The runner initiates the connections to Cloud and to the
system under test. Browser flows also need [browser support](INSTALL.md) or
a compatible Playwright server specified by `BT_BROWSER_ENDPOINT`.

## Connect

Use a Cloud instance with external CLI support. Set the instance base URL
without an API suffix. Supply a scoped CLI token in the runner's secret store
as `BT_CLOUD_TOKEN`. Avoid printing it or putting it in the command line.
Use HTTPS. HTTP is accepted only for local development on loopback. Redirects
are disabled.

```bash
export BT_CLOUD_URL=https://breaktest.customer.example
bt cloud projects
bt cloud scenarios --project webshop
bt cloud show cloud://webshop/checkout
bt cloud versions cloud://webshop/checkout
```

Discovery commands return JSON. A project can be a name or ID. The project
in the URI takes precedence over `--cloud-project` or `BT_CLOUD_PROJECT`.
If omitted, Cloud selects the token's project or the default project.
A project-bound token cannot access another project.

| Operation | Token scopes |
| --- | --- |
| Discover projects, scenarios and versions | `scenarios:read` |
| Download, validate or execute a Cloud scenario | `scenarios:read`, `scenarios:download` |
| Publish a scenario | `scenarios:write` |
| Stream and finalize results | `runs:create`, `results:write` |

Grant the union of the scopes required by the job. Restrict publication to
trusted authors. A scenario contains executable code and can access resources
on the runner. Run only trusted packages, isolate CI jobs and restrict the
credentials and network access available to each job.

## Execute and override

```bash
# Use Cloud as the source, with local results only.
bt validate cloud://webshop/checkout
bt run cloud://webshop/checkout@12 --report checkout.html

# Use Cloud for both the source and live results.
bt run cloud://webshop/checkout@12 --cloud \
  --profile acceptance --users 50 --duration 10m --ramp-up 1m \
  --base-url https://acceptance.example --data-file data/users.csv=./ci/users.csv \
  --secret-file /run/secrets/checkout.json

# Use a local test and stream its results.
bt run ./performance --test checkout --cloud --cloud-project webshop
```

Only native BreakTest load scenarios are supported. The scenario selects its
packed test. Use a numeric version to pin a run or omit `@12` to resolve the
current scenario. A download of an edited Cloud scenario may create a new
snapshot. To use a package offline, download it while connected and use its
local file path later.

```bash
bt cloud pull cloud://webshop/checkout@12 -o checkout.btz
bt run checkout.btz --test checkout
```

The standard `bt run` load, profile, browser and secret options apply.
`--base-url` sets the HTTP and browser base URL for relative requests across
flows. Absolute requests retain their destinations. `--data-file` replaces
a declared profile data path with a local file of the same extension in all
matching profiles. Repeat it for more files. These overrides affect only
this execution. Configuration inputs are resolved at packaging time.
Use runtime secret bindings for credentials.

When a Cloud URI is used, saved runs default to `./results` in the runner's
working directory. Use `--results-dir` to choose another location.
`bt validate` downloads and validates locally without streaming a load run.

## Publish scripts and data

```bash
bt cloud push ./performance --project webshop --scenario checkout --test checkout
bt cloud push checkout.btz --project webshop --scenario checkout --test checkout
bt run ./performance --test checkout --cloud --cloud-upload-scenario \
  --cloud-project webshop --cloud-scenario checkout
```

Scenario upload is **off by default**. With upload enabled the runner packs
the local project, including its profiles, modules, configuration inputs and
referenced data. Review the whole package before publishing it. Use
`--secret-file` or `--secret` at execution time for credentials. Hardcoded
values in scripts, test files and configuration inputs can travel with the
package. Incomplete archives produced by `bt pack --no-data` and detected
private keys or certificates are refused.

The CLI checks for the same package digest and test before uploading bytes.
An unchanged version is reused. Changed content creates a new version.
Cloud protects manually maintained scenarios against overwrites.
Use an explicit stable scenario name for CI. By default the name is the
selected test or the project name, prefixed with the GitHub repository
when available. Downloading an existing scenario never republishes it.

Downloads verify SHA-256 and the archive manifest before use. Cloud rechecks
download authorization on each execution, including cache hits. The local
cache under `~/.bt/cloud` is separated by instance, token and project.
Set `BT_CLOUD_CACHE_DIR` to use an isolated job directory, or `--no-cache`
to skip cache reads and writes. Downloads clean up packages older than 30 days
in the active cache scope. Treat cached packages as sensitive and remove
the cache when retiring a runner.

## Streaming and diagnostics

With `--cloud`, Cloud receives execution settings, threshold outcomes, live
results and available CI metadata. The CLI prints the result link and adds
it to GitHub summaries. A local database remains active for reports.
Do not combine `--cloud` with `--no-db` or a separately configured `--db-url`.
Open workloads need a maximum concurrent user limit.

**By default Cloud receives failed-sample diagnostics, including available
request and response bodies and browser screenshots.** These may contain
sensitive information. Set each capture option to `false` as needed, for
example `--cloud-response-bodies=false`. Disabling Cloud capture does not
change local retention.

| Run option | Environment variable | Default |
| --- | --- | --- |
| `--cloud-url` | `BT_CLOUD_URL` | Required for Cloud operations |
| Environment only | `BT_CLOUD_TOKEN` | Required for Cloud operations |
| `--cloud-project` | `BT_CLOUD_PROJECT` | Resolved by Cloud |
| `--cloud-scenario` | `BT_CLOUD_SCENARIO` | Derived for local projects |
| `--cloud-environment` | `BT_CLOUD_ENVIRONMENT` | Optional run label |
| `--cloud` | `BT_CLOUD_ENABLED` | false |
| `--cloud-required` | `BT_CLOUD_REQUIRED` | false |
| `--cloud-upload-scenario` | `BT_CLOUD_UPLOAD_SCENARIO` | false |
| `--no-cache` | `BT_CLOUD_NO_CACHE` | false |
| `--cloud-error-details` | `BT_CLOUD_ERROR_DETAILS` | true |
| `--cloud-request-bodies` | `BT_CLOUD_REQUEST_BODIES` | true |
| `--cloud-response-bodies` | `BT_CLOUD_RESPONSE_BODIES` | The test's `saveFailedResponseBodies` (true) |
| `--cloud-screenshots` | `BT_CLOUD_SCREENSHOTS` | true |

If result registration fails due to a connection outage or server failure,
the default is to warn and continue locally. Delivery failures during the
run also produce warnings. `--cloud-required` enables streaming and makes
delivery failures fatal. Authentication and configuration errors stop
registration. Explicit package uploads and downloads must succeed. Failed
thresholds still fail the command and retain [local reports](REPORTS.md).

## GitHub Actions

A runner image containing `bt` can execute a published scenario without a
source checkout. Supply credentials only to the step that needs them.

```yaml
- name: Run checkout
  env:
    BT_CLOUD_URL: ${{ vars.BT_CLOUD_URL }}
    BT_CLOUD_TOKEN: ${{ secrets.BT_CLOUD_TOKEN }}
    BT_CLOUD_ENVIRONMENT: acceptance
  run: |
    bt run cloud://webshop/checkout@12 --cloud --github-summary \
      --report artifacts/checkout.html

- name: Upload report
  if: always()
  uses: actions/upload-artifact@043fb46d1a93c77aae656e7c1c64a875d1fc6a0a # v7.0.1
  with:
    name: checkout-report
    path: artifacts/
```
