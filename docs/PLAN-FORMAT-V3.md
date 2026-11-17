# Plan format version 3

Written 2026-11-15. Version 3 replaces version 2 in one step: `version: 3` is the only format
the tools read. There is no converter and no old key is accepted; an old key is an
`unknown key` error like any other typo.

What changed, in the order of a plan file:

| Version 2 | Version 3 |
|---|---|
| `defaults` (http, headers, cookies, scripts) | on each profile |
| `headerProfiles` | `shared.headers` |
| `fragments` | `shared.transactions` |
| `tests.<id>.workloads`, `enabled` | `tests.<id>.flows`, required `duration`, `profile`; no default test |
| workload `users` / `rampUp` / `duration` / `iterations` / `rate`, old `stages` | `stages` only, plus `loops`, `duration`, `pacing` per user |
| workload `profile`, `onError` | test `profile`; flow `onError` |
| request name defaults to `METHOD path` | defaults to the path |
| `parallel.maxConcurrency` default 6 | default 100 |

## Order of the file

Writers (importers, Studio) write the keys in this order, so the short parts come first:

```yaml
version: 3
name: Shop
description: Browsing and checkout
# include: [flows/, shared/headers/, shared/transactions/]   # only in a project's breaktest.yaml, see "include"
seed: 42            # optional
tests: {}
profiles: {}
shared: {}
flows: {}
```

## Tests

A test has a required `duration`, the hard stop of the whole run, an optional `profile` used
by all its flows (default: the default profile), and `flows`: the list of flow entries.
`setup`, `teardown` and `order` are unchanged. With `order: sequence` an entry starts when the
one before it has finished, so every entry but the last must end on its own: a closed one
through `loops`, a per-user `duration` or a last stage of `users: 0`, an open one through
stages that end on a rate of 0 (`sequence-never-ends`, an error, otherwise).

```yaml
tests:
  load:
    duration: 10m
    profile: acceptance
    flows:
      - flow: browse
        name: Browsers            # name in the results; default: the flow's name
        stages:                   # closed model, the default
          - {users: 20, ramp: 1m}
          - {users: 50, ramp: 2m, hold: 5m}
          - {users: 10, ramp: 30s}
        pacing: {min: 10s, max: 20s, distribution: random}
      - flow: checkout
        model: open
        stages:
          - {rate: 0.1, rampTo: 1, ramp: 2m}
          - {rate: 1, ramp: 5m}
        arrivals: random
        maxUsers: 20
  smoke:
    duration: 1m
    flows:
      - {flow: browse, loops: 1}
      - {flow: checkout, loops: 1}
```

There is no default test and no `enabled` key. `bt run` always needs `--test`; without it
the error lists the test names. `bt validate` without `--test` runs every flow of the plan
once.

The run ends at `duration`: users still busy stop where they are, then teardowns run. It ends
earlier when every user has finished (through `loops`, a per-user `duration`, or stages that
end at 0 users).

### Closed model (`model: closed`, the default)

`stages` is a list; each stage has

- `users`: the number of users to reach,
- `ramp`: the time over which the number changes evenly (default 0: at once),
- `hold` (optional): time to stay at `users` before the next stage starts.

A stage starts when the one before it has finished its ramp and its `hold`. The last stage
holds until the test's `duration` ends, so a `hold` there has no meaning (warning). Users that
leave on a ramp down finish their iteration first. Without `stages` the flow runs with one
user: `stages: [{users: 1}]`.

Per user, on the flow entry:

- no limit (default): a user iterates until the test ends or a stage removes it;
- `loops: 5`: a user leaves after this many iterations;
- `duration: 5m`: a user starts no new iteration once it has run this long, counted from its
  own start. `loops` and `duration` together: whichever comes first;
- `pacing`: time from the start of one iteration to the start of the next; a user that has
  done its last iteration leaves without waiting for it. `pacing: 15s` is fixed; `pacing: {min: 10s, max: 20s, distribution: random}` picks per iteration.
  `distribution` is `fixed` (uses `min`), `random` (even between `min` and `max`, the default
  when `max` is given) or `gaussian` (around the middle, never outside).

### Open model (`model: open`)

Users arrive at a rate and each runs the flow once. `stages` is a list; each stage has

- `rate`: new users per second at the start of the stage (default: where the stage before
  ended, 0 for the first). A number is per second; text can carry a unit: `6/min`, `2/s`;
- `rampTo`: new users per second at the end of the stage (default: `rate`, a constant stage);
- `ramp`: the time the change takes;
- `hold` (optional): time to stay at the end rate before the next stage starts.

After the last stage its end rate goes on until the test's `duration`. Stages that end on a
rate of 0 end there: `stages: [{rate: 5, ramp: 2m}, {rate: 0}]` brings users for two minutes
and is done when they have finished. A rate is a finite number, 0 or more. `arrivals: random`
and `maxUsers` are unchanged; `maxUsers` is at least 1 and counts the users of the entry on
all workers together. `loops`, `duration` and `pacing` do not apply.

### Unchanged on a flow entry

`name`, `startAfter`, `newUserEachIteration`, `maxRate`, `rateScope`.

### Command line

`bt run --test <name>` is required. `--profile` replaces the test's profile. `--duration`
replaces the test's duration. `--users` and `--ramp-up` replace a closed entry's stages by one
stage; `--rate` replaces an open entry's stages by one constant stage. `--workload <name>`
limits `--users`, `--ramp-up` and `--rate` to one flow entry, by its name; `--duration` is the
test's. All of them apply to the test named by `--test` only: `--workload` must name one of
its entries, `--users` needs a closed entry in it and `--rate` an open one. `--on-error continue|stop|nextIteration|stopUser|stopTest` overrides every flow's
`onError` for one execution.

## Profiles and settings

Top-level `defaults` is gone. A profile holds everything that used to be there, plus its
variables. Profiles stand alone: a profile does not inherit from another one.

```yaml
profiles:
  local:
    default: true
    http:
      baseUrl: http://localhost:8080
      connectTimeout: 10s
      responseTimeout: 60s
      version: auto              # the default: negotiated
    headers:
      User-Agent: BreakTest
    cookies: true                # default true
    scripts: {timeout: 5s}
    variables:
      tenant: demo
  acceptance:
    http: {baseUrl: https://shop.acceptance.example}
    headers: {User-Agent: BreakTest}
    variables: {tenant: acc}
```

`http.version` defaults to `auto`; `http.followRedirects` to false. `cookies` is now a plain
true/false. A profile's `files` (value files and CSV files) are unchanged. A plan without
profiles runs with the built-in settings; a request with a `path` then has no base URL, which
is an error.

A flow can override profile settings. The overrides apply on top of whichever profile runs.
A flow can also name the `profile` its validation runs use (default: the default profile);
load tests ignore it, there the test decides.

```yaml
flows:
  checkout:
    name: Purchase
    profile: acceptance          # validation runs only
    onError: continue            # default: stop
    overrides:
      http: {responseTimeout: 120s}
      headers: {X-Channel: web}
      variables: {basket: large}
    steps: []
```

`overrides` takes `http`, `headers` and `variables`. `http.maxConnectionsPerHost` and
`http.clientCertificate` are per profile only. Maps (`headers`, `variables`, `http.hosts`)
merge key by key; other settings replace.

Precedence, highest first: request > flow `overrides` > the chosen profile > built-in.
For headers: request `headers` > `useHeaders` sets, in order > flow overrides > profile.

Which profile is chosen:

- a load test: `--profile`, else the test's `profile`, else the default profile;
- a validation run: `--profile`, else the flow's `profile`, else the default profile.

The default profile is the one with `default: true`, or the only one. A plan with several
profiles and none marked has no default: a test or a flow that names no `profile` is then an
error (`no-default-profile`), and nothing runs without a profile. A value the chosen profile
leaves unset is the built-in one (connect timeout 10s, response timeout 60s, version `auto`),
also when a validation run uses a flow's own profile next to the default one. Script timeout and
client certificate are taken once per run, from the run's profile (for a validation run
without `--profile`: the default profile).

## Flow `onError`

What a user does after a failed request, sample or script step:

- `stop` (default): the iteration ends there; the user starts its next iteration.
- `continue`: the user goes on with the next step.

This replaces the workload's `onError`; a flow has no setting that stops the user or the test
on a failure. An `endIfFailed: user` or `endIfFailed: test` step does that, but only in a flow
with `onError: continue`: there the user goes on after a failure and reaches the step. Under
the default `onError: stop` the iteration has already ended at the failed step, so
`endIfFailed` never acts; `bt check` warns (`end-if-failed-unreached`). For one execution,
`bt run --on-error stopUser|stopTest` stops the user or the test at the first failure.

## Shared

One container for everything flows share. It replaces `headerProfiles` and `fragments`.

```yaml
shared:
  headers:
    api: {Accept: application/json}
    json: {Content-Type: application/json}
  transactions:
    home:
      steps:
        - transaction:
            name: Open homepage
            steps:
              - request: {path: /api/home, useHeaders: [api]}
```

`useHeaders: [api, json]` names sets in `shared.headers`. `call: home` runs the steps of
`shared.transactions.home`.

A project folder follows the same organisation, one item per file, the file name being the id:

```
breaktest.yaml                    version, name, include, tests, profiles
flows/browse.yaml                 a flow
shared/headers/api.yaml           a header set: a mapping of header name to value
shared/transactions/home.yaml     a shared transaction: `steps:`
```

Items may also be written in `breaktest.yaml` under `shared`; an id is used once.

### `include`: the files of a project

`breaktest.yaml` is the base file of a project, and it names the files that belong to it:

```yaml
version: 3
name: Shop
include: [flows/, shared/headers/, shared/transactions/]
```

- A **folder** (`flows/`; the trailing slash is optional when the folder exists) includes every
  `*.yaml` / `*.yml` file directly in it, not those in folders below it. A file added to an
  included folder is read without a change to the manifest.
- A **pattern** includes the YAML files it matches: `flows/*.yaml`, `flows/checkout-*.yaml`;
  `*` and `?` stay within one folder, `**` goes through folders (`'**/*.yaml'`, quoted because
  it starts with `*`).
- A **single file**: `flows/browse.yaml`.

A YAML file is one whose name ends in `.yaml` or `.yml`, in any case (`UP.YAML` too). A folder
or pattern leaves out hidden files, whose name starts with `.` (`flows/.draft.yaml`), and does
not look into hidden folders; `bt check` warns for each hidden YAML file such an entry leaves
out (`not-included`). A hidden file is read when an entry names it. These rules are the same
for files on disk, unsaved text in Studio and files in a packed project (`.btz`).

Entries are relative to `breaktest.yaml` and stay inside the project folder: an absolute path
or one with `..` is an error (`include-path`). So is a file or folder that is a link leading
outside the project folder (links that stay inside it are fine). A file that several entries
name is read once. `breaktest.yaml` itself is never one of its files: folders and patterns
(`'**/*.yaml'`) leave it out, and an entry naming it is an error (`include-path`). On a file
system that ignores case, an entry is read with the names on disk: `flows/Main.yaml` names the
file `flows/main.yaml`, whose id is `main`, and `Flows/` the folder `flows/`.

What an included file is, is decided by where it is: a file in a `flows/` folder is a flow, in
`shared/headers/` a header set, in `shared/transactions/` a shared transaction. A file somewhere
else says it itself with its schema line, which also wins over the folder:
`# yaml-language-server: $schema=.../flow.schema.json` (`flow`, `headers` or `fragment`; a
`#...` or `?...` after the file name is allowed). An
included file that is neither is an error naming the file (`include-kind`). The id is the file
name without its extension; an id that is also written in `breaktest.yaml`, or in another
included file, is an error.

Nothing is read that `include` does not cover:

- A manifest without `include` holds only what is written in it.
- A YAML file in `flows/`, `shared/headers/` or `shared/transactions/` that no entry includes
  is not read; `bt check` warns for each one (`not-included`: "`flows/old.yaml` is not included
  by breaktest.yaml").
- An entry that matches no file is a warning (`include-empty`).
- `include` is for a project's `breaktest.yaml`; in a single-file plan it is an error
  (`include-not-project`). The `include: file.yaml` step, which puts the steps of a file in
  place, is something else and works everywhere.

Writers put `include` after `description`, on one line when it is short. Tools that add a file
to a project (Studio's new flow / header set / shared transaction, HAR import into a project,
the agent's `file_create`) change the list only when no entry covers the new file, and never
widen it: when no entry names anything in the file's folder they add the folder (`flows/`);
when entries already name single files or patterns there (`flows/checkout-*.yaml`), they add
the file itself (`flows/new.yaml`), so files left out on purpose stay out. A hidden new file is
added by name. `include:` without a value (or `null`) becomes the list. Deleting a file in
Studio or with the agent's `file_delete` removes an entry that names exactly that file; folder
and pattern entries stay. These tools change the manifest as text, so its comments, alignment,
indentation and line ends stay as they are; when the list is written in a way they cannot
change safely, they say so and change nothing (Studio then does not create the file).

There is no converter from projects written before `include` existed: add
`include: [flows/, shared/headers/, shared/transactions/]` to their `breaktest.yaml`.

## Requests

- `name` defaults to the path as written in the plan: `${variables}` unresolved, no query
  string, no method. With `url` it is the part after the host. Results use this name.
  Importers write `name` only when it differs from that.
- `id`: optional stable identity of this request, unique in the project, for example
  `id: api-csrf`. Letters, digits, `-` and `_`, at most 32. It links the request to its
  recording and lets tools find it; it never changes what is sent. `rec` is the old name,
  still read (giving both is an error). Two requests with one `id` are a warning. HAR import
  writes one per request, after the target, `query` and `useHeaders`, made from the request
  (`/api/csrf` is `api-csrf`, `POST /api/orders` is `post-api-orders`, `/` is `home`; `-2`,
  `-3` when taken), and it differs from every id already in the plan or project it is
  imported into. What was recorded is kept beside the plan, by this id: see
  [RECORDED-STORE.md](RECORDED-STORE.md).
- `useHeaders` is written on one line: `useHeaders: [api, json]`.

```yaml
- request:
    path: /api/orders/${orderId}     # name in the results: /api/orders/${orderId}
    useHeaders: [api, json]
    id: k1f3
```

## Other defaults

- `parallel.maxConcurrency`: 100.
- Writers leave out every value that equals its default (`method: GET`, `model: closed`,
  `version: auto`, `maxConcurrency: 100`, `onError: stop`, ...).
