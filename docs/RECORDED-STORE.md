# The store of recordings

A HAR import (`bt import-har`, `bt record`, Studio's import into a new project or an open
project) gives every request a readable `id` (`api-csrf`) and keeps what was recorded for it: the request
as the browser sent it and the response it got. Studio uses this after a validation run to
compare the recorded response with the one the run got. The engine never reads the store.

BreakTest JMX imports use the root `testplan.jmx` and skip archived plan versions. For each
recording manifest linked by the current plan, the importer saves the active capture under
`recorded/history/`. When a manifest has no active capture ID, it uses the last capture.
Samplers with only an exchange ID import matching exchanges from current captures. Expanded
module calls receive distinct request IDs. Studio’s **Recordings** dialog lets you inspect
a stored request or response before running the plan. Orphan cleanup preserves capture history.

A NeoLoad import (`bt import-neoload`, Studio's import) keeps what NeoLoad recorded for each
request it converts, in `recorded/history/` too: the request from `recorded-requests/req_<uid>.txt`
(its request line, headers and body; the body from the project when the file has none), the
status line and headers NeoLoad keeps in the project's configuration, and the body from the
file `responsePageFileDescription` names in `recorded-responses/`. A request NeoLoad has no
recording of gets no `id`. NeoLoad projects are correlated by hand already, so no correlation
is proposed from these recordings.

## Where

| Project | Store |
| --- | --- |
| Project folder (`breaktest.config.ts`) | `recorded/` in the project folder |
| Single project file `shop.ts` | `shop.recorded/` beside it |

Imports always make or extend a project folder, so they write to `recorded/`; a single file's
store is for plans written by hand. A single file gets a folder named after the file, not a shared `recorded/`: two files
in one folder each number their ids on their own, so a shared folder would mix them up.
The API of the id is in [TYPESCRIPT.md](TYPESCRIPT.md#requests).

## Files

One recording per id, so that a request and its recording are found, moved, reviewed and
deleted one by one, and an import never rewrites what an earlier import wrote:

```
recorded/
  k1f3.json             the recording
  k1f3.response.body    its response body, only when that is not kept in the JSON
  k1f3.request.body     its request body, likewise
```

`<id>.json` is pretty-printed JSON, UTF-8, one header per line:

```json
{
  "version": 1,
  "id": "k1f3",
  "source": "shop.har",
  "startedAt": "2026-11-10T10:00:00.000Z",
  "request": {
    "method": "POST",
    "url": "https://shop.example.com/api/login",
    "httpVersion": "HTTP/2",
    "headers": [
      "Accept: application/json",
      "Cookie: session=abc"
    ],
    "body": { "mimeType": "application/json", "size": 15, "text": "{\"user\":\"anna\"}" }
  },
  "response": {
    "status": 200,
    "statusText": "OK",
    "httpVersion": "HTTP/2",
    "headers": [
      "Content-Type: application/json"
    ],
    "body": { "mimeType": "application/json", "size": 16, "text": "{\"token\":\"abc\"}\n" }
  },
  "timings": { "connect": 10.5, "dns": 2.0, "receive": 8.5, "send": 0.5, "total": 51.5, "wait": 30.0 }
}
```

- `version`: 1. A reader refuses a newer version.
- `source`: the name of the HAR file; `startedAt`: as the HAR has it.
- `headers`: `Name: value`, in the recorded order, repeats included.
- `timings`: milliseconds, from the HAR's `time` (`total`) and `timings`; a phase the HAR
  does not have is left out.
- `body` is absent when there was none. It is always the decoded body (not compressed), with
  its `mimeType` and its `size` in bytes, and exactly one of:
  - `text`: the body, when it is UTF-8 text of at most 64 KiB;
  - `file`: the name of the file beside the JSON that holds the bytes as they are. Used for
    binary bodies and for text over 64 KiB, so the JSON stays small and readable and the
    body can be opened with any tool;
  - `omitted`: why it is not stored: it is larger than 8 MiB, or the recording did not have
    it (browsers drop bodies; then `size` is what the HAR says).
- A form the HAR kept only as parameters is stored as text, one `name=value` a line; an
  uploaded file as `name=@filename`.

An SSE connection stores its ordered event trail in `serverSentEvents`. Each item includes
`time` in Unix seconds, the effective `event` name, the last event `id`, and the complete
UTF-8 `data` string. The proxy also includes the transaction marker active at arrival when
one was set. A partial capture sets `serverSentEventsTruncated`. In a HAR export the
corresponding fields are `_serverSentEvents` and `_serverSentEventsTruncated`.

The 64 KiB line is also what a validation run keeps of a response body, so a body in the
JSON can always be compared in full.

## In git

The files are text where the content is text, change only when a recording is imported or
removed, and are named by id, so moving or renaming a request changes nothing here. Commit
the folder to share recordings with the team, or ignore it (`recorded/`, `*.recorded/`):
the project runs the same without it. **Recordings hold what was really sent**, cookies,
tokens and passwords included: look before committing them.

## `bt pack`

Leaves the store out. A run never needs it, it can be large, and it holds recorded
credentials. `bt pack --include 'recorded/*'` adds it for whoever wants it in the archive.

## Staying in step with the project

Requests and recordings are matched by id only.

- Moving or renaming a request: nothing to do.
- Duplicating a step in Studio: the copy's requests get no `id`.
- Code copied in the source editor keeps its `id`. Studio's *Recordings…* lists ids that more
  than one request carries and takes them off the copies.
- Deleting a request (or a flow file) leaves its recording. Studio says so when it happens;
  *Remove orphaned recordings* deletes every recording no request names, after a question.
  `bt check` lists them as `orphaned-recording` warnings. Both read the source without running
  it: a request names a recording with a string literal `id` in its options, also
  through a spread or a variable of a constant object of the project. A spread inside
  `headers`, `query` or `json` (how imports share header sets) changes nothing. When a
  request's id cannot be known that way (`id: vu.vars.x`, options built by a function, a
  computed key), no recording counts as orphaned: removal is refused with the file and line of
  that request, and `bt check` warns about none. Removal counts unsaved edits and is refused
  while the project cannot be read, since such a project names no recordings at all.
- An id in the project without a recording is harmless: there is nothing to compare with.
- Importing over an existing project file does not clear the store; the old recordings become
  orphans.

- A file counts as a recording only when it reads as one: it has this format's `version` and an
  `id` equal to its file name. Any other file in the folder is never listed or deleted. An
  import never replaces a file that is already there; new ids avoid every name in the folder.

## What the engine reports

In a validation run that prints events (`bt validate --events`, what Studio starts), each
request's `sample` event carries `rec` (the request's `id`; the wire name is unchanged) (when the request has one) and `variables`: the
user's variables after the request, sorted by name, as
`{"name": …, "value": …, "changed": true|false}`. `changed` compares with just before the
request, so it covers its `before` scripts, extractors and `after` scripts. A value is cut
at 4096 bytes (`"truncated": true`). Load runs take no such snapshots: the two places that
take them are only reached by a validation run that prints events
(`crates/bt-engine/src/exec/inspect.rs`, checked by `crates/bt-engine/tests/inspect.rs`).
