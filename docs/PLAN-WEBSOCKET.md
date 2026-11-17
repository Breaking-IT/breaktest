> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Plan: WebSocket, at parity with Java BreakTest

Written 2026-11-12. Follows [PLAN-K6-GATLING.md](PLAN-K6-GATLING.md), whose work packages end
at WP16. [PLAN-NEXT.md](PLAN-NEXT.md) put WebSocket out of scope until HTTP parity was done;
this plan brings it in.

Source of truth for behaviour: Java BreakTest (`~/git/breakingit/breaktest`, the JMeter-based app this engine replaces; other docs call it "the fork"),
`src/protocol/http/src/main/java/org/apache/jmeter/protocol/websocket/sampler/` and the
"WebSocket Sessions" section of `xdocs/usermanual/breaktest-features.xml`. Where this plan
says "as Java BreakTest", that code and text decide.

## Why now

The corpus has WebSocket in 30-odd of 440 plans, and none of it converts today
(`docs/corpus-scoreboard.md`): the plugin most of them use (`OpenWebSocketSampler` 17 files,
`RequestResponseWebSocketSampler` 14, `SingleReadWebSocketSampler` 12,
`SingleWriteWebSocketSampler` 10, `CloseWebSocketSampler` 6, `PingPongSampler` 4) and the
Java BreakTest's own samplers (`WebSocketConnectSampler` 3, `WebSocketSendWaitSampler` 2, `WebSocketCloseSampler` 1).
The HAR importer drops WebSocket exchanges (`crates/bt-recorder/src/har.rs:378`) and the JMX
registry marks them out of scope (`crates/bt-import/src/registry.rs:58`).

## What Java BreakTest has, and where it lands

| Java BreakTest | Behaviour | Here | WP |
|---|---|---|---|
| WebSocket Connect | `ws://`/`wss://` URL, required session name, handshake reported as a GET sample (101, or the rejected status and body) | `wsConnect` step | 17 |
| | When session already exists: Close and reconnect (default) / Reuse if connected / Fail if exists | `ifExists: reconnect \| reuse \| fail` | 17 |
| | Count incoming messages as samples (default on), one successful sample per complete message | **Changed:** off by default. A message a named `on` handler matches is recorded under that handler's name; other messages only when `incomingName` is set | 17, 19 |
| | Fail on unexpected disconnect (default on): one failed sample for a server close (also 1000) or transport error | `failOnDisconnect` | 17 |
| | Ignore text matching regex, ignore binary prefix (hex) | `ignore: { text, binaryPrefix }` | 17 |
| | Ping/pong handled without samples (default), pong always automatic | **Changed:** always handled in the background, never recorded; no setting | 17 |
| | No permessage-deflate | **Changed:** supported (`compression`) | 17 |
| | Maximum incoming message bytes (1 MiB), oversize aborts the session; fragments assembled first | `maxMessageSize` | 17 |
| | Headers: own table first, then the closest header manager, case-insensitive; transport-owned headers rejected on Connect, ignored when inherited | `headers`, `useHeaders`, `defaults.headers` | 17 |
| | `Sec-WebSocket-Protocol` negotiated as a list; no HTTP/2 extended CONNECT | `protocols: [...]` | 17 |
| | Cookie Manager used both ways: `ws` as `http`, `wss` as `https`; Set-Cookie from 101 and from rejections | user cookie jar | 17 |
| | Proxy (CONNECT tunnel for ws and wss), client certificate, permissive TLS, TLS versions | `defaults.http` / step `proxy`, `sourceAddress`, `hosts` | 17 |
| | Timeouts 10 s for connect, send, close | `timeout` | 17 |
| | Sessions per virtual user, kept across same-user iterations, closed before a new user's variables reset and when the user ends | session registry on `User` | 17 |
| WebSocket Send | Send only: UTF-8 text, or hex bytes (spaces, tabs, newlines allowed); elapsed is sending time | `wsSend` with `text` or `binary` | 17 |
| | Recorded send offset: wait for the rest of the offset from connection start, send at once if late | `at: 1.250s` | 17 |
| | Send and Wait: subscribe before sending; next message / text regex (find) / binary containing hex; wait timeout 10 s separate from send timeout; expiry fails the step, session stays usable; one wait per session; connect filters apply; ping/pong never satisfies it; the reply becomes the step's response with no extra incoming sample; assertions and extractors run on it | `wsSend.wait` with `extract` / `assert` | 18 |
| WebSocket Close | Sends close, waits for the peer's close (timeout fails it); fails when the session is missing or already closed, and still removes the entry | `wsClose` | 17 |
| WebSocket Match | Children of Connect; exact text / text regex (find) / binary hex anywhere in a binary message; every matching handler runs; arrival order within a handler; handlers concurrent with each other and the main flow; not triggered by ping/pong; not suppressed by incoming filters or by Send and Wait | `wsConnect.on: [...]` | 19 |
| | Save message to variable: whole text, or binary as lossless hex; set before the block runs; engine variables refused | `save` | 19 |
| | Queue bounded to 64 messages and 4 MiB; overflow stops that handler with `WS_HANDLER_OVERFLOW` | same | 19 |
| | Close / disconnect / replacement stop handlers after the running block; a handler may close its own session; new-user iteration and user end stop them at once; same-user iterations keep them with the connection; reuse keeps the original handlers | same | 19 |
| | Handler samples go through the normal path with their own transaction scope | same | 19 |
| HAR import | Sessions `websocket-1..n` in time order; Connect where the connection opened; outgoing text and binary as Send only with the recorded offset; client-initiated close as Close; received messages kept as reference | `bt-recorder` | 20 |
| JMX | Java BreakTest samplers and Match; control characters saved with a Base64 UTF-16 marker | `bt-import` | 20 |
| GUI | Recorded messages tab (time, direction, type, text/hex), Binary view in results (offset, hex, ASCII) | Studio | 21 |
| AI Repair | Session and Send/Wait settings, message search, correlation candidates from received messages | `bt-agent` | 21 |

Beyond Java BreakTest, because the corpus needs it: a `wsReceive` step and an opt-in receive
buffer, so the plugin's `SingleReadWebSocketSampler` converts (WP18).

## Decided

| Question | Decision |
|---|---|
| Codec | Our own RFC 6455 client codec in `bt-engine`, beside `lean.rs`: masking, fragmentation, control frames, close handshake. Same reasons as the lean HTTP/1.1 and HTTP/2 paths: no per-connection allocations we do not control, read buffers from `Net`'s pool. `tokio-tungstenite` is the fallback if the Autobahn suite (below) does not pass by the end of WP17. |
| Where a connection comes from | `Client::open` (`http.rs:1071`) for DNS, fixed hosts, source address, proxy tunnel and timings; `Tls` with ALPN set to `http/1.1` only. The connection never enters the HTTP pool. |
| Who reads the socket | A reader future per session, kept by the user and polled by `User::drive`, the same driver that polls `background` branches (`exec/background.rs`). No extra threads; nothing crosses workers. |
| Match handlers | Branches in the user's `Backgrounds`, fed by a bounded queue, so they inherit stop, cancel, `onError` and keep-across-iterations behaviour that WP2 already built and tested. |
| Incoming messages in the results | Not recorded unless named. A message matched by an `on` handler that has a `name` is recorded under that name, once per named handler that matched it. A message no handler matched (and no wait consumed) is recorded under `incomingName` when the connect sets one, and dropped otherwise. A reply consumed by `wsSend.wait` / `wsReceive` is that step's response, never a separate sample. |
| Their place in the totals | A new `metrics::Kind::Message` with its own summary line: request counts, throughput, error rate and percentiles of requests do not include pushed messages. BreakTest DB rows get `protocol` `ws` / `wss`. Thresholds (WP12) filter on kind. |
| Ping/pong | Answered automatically in the background and never recorded or timed. No setting, no ping step. |
| Compression | permessage-deflate (RFC 7692) in WP17, beyond Java BreakTest. See WP17 for the memory cost. |
| Scripts | No JavaScript API to send or close; steps do that. Handler scripts can read `ws.message`. |
| Regex | `bt_plan::pattern::Pattern`, so Java patterns from imported plans keep working (find semantics, as Java BreakTest). |
| Hex | One parser in `bt-plan`: whitespace ignored, even number of digits, at least one byte. Used for payloads, prefixes, wait and match sequences. |
| Session name | `session`, default `default` (as Java BreakTest's property default). Each user has its own names. |
| Not doing (as Java BreakTest) | HTTP/2 extended CONNECT (RFC 8441), HTTP/3. Authorization manager not applied; an explicit `Authorization` header works. |
| SSE | Not in this plan. WP19 keeps the handler queue, reader-in-`User::drive` and `Kind::Message` free of WebSocket specifics, so an SSE plan written after WebSocket lands can reuse them for the 6 `SseSampler` corpus files. |

## Plan format

```yaml
- wsConnect:
    name: open chat                       # results label; default "connect <session>"
    session: chat                         # default "default"
    url: wss://${host}/hub?id=${id}
    headers: { Authorization: Bearer ${token} }
    useHeaders: [browser]
    protocols: [json, v2.chat]            # Sec-WebSocket-Protocol
    ifExists: reconnect                   # reconnect | reuse | fail
    incomingName: wsIncoming              # record unmatched messages under this name; absent: not recorded
    failOnDisconnect: true
    ignore: { text: '^\{"type":6\}', binaryPrefix: "01 02" }
    compression: false                    # permessage-deflate; default false
    maxMessageSize: 1MiB
    buffer: 0                             # unconsumed messages kept for a later wait (WP18)
    timeout: 10s
    assert: [ { status: 101 } ]           # on the handshake
    extract: { sid: { header: Sec-WebSocket-Accept } }
    on:                                   # WP19
      - text: ping                        # or regex: ..., or binary: "07 95 03"
        steps:                            # no name: matched messages are not recorded
          - wsSend: { session: chat, text: pong }
      - name: page ready                  # matched messages recorded as samples named "page ready"
        regex: 'process ready for page: (.*?) done'
        save: receivedMessage
        extract: { page: { regex: 'page: (\d+)' } }
        steps:
          - request: { path: /pages/${page} }

- wsSend:
    session: chat
    text: '{"protocol":"json","version":1}\u001e'   # or binary: "0a 0b ..."
    at: 1.250s                            # recorded offset from connection start
    timeout: 10s
    wait:                                 # absent: send only
      regex: '"type":1'                   # or next: true, or binary: "..."
      timeout: 10s
    extract: { msgId: { jsonPath: $.id } }
    assert: [ { contains: '"ok":true' } ]

- wsReceive:                              # WP18, beyond Java BreakTest
    session: chat
    regex: '"type":3'                     # or next: true, or binary: "..."
    timeout: 10s
    optional: false                       # true: a timeout is not a failure (plugin's "optional")

- wsClose:
    session: chat
    code: 1000                            # default 1000
    reason: ""
    timeout: 10s
```

Validation (`bt-plan/src/validate`): one of `text` / `regex` / `binary` (/ `next`) per
condition; patterns compile; hex parses; `save` is not an engine name; `at`, `wait` and
`buffer` are durations or counts in range; transport-owned headers (`Host`, `Connection`,
`Upgrade`, `Sec-WebSocket-Key/Version/Extensions`) are errors on the step; a `wsSend`,
`wsReceive` or `wsClose` whose session no `wsConnect` before it on any path in the flow graph
opens is a warning (sessions can come from an earlier iteration, so not an error);
`on` is only allowed on `wsConnect`.

## How the work is split

```
WP17 transport, connect/send/close, plan format for all steps
 ├─ WP18 send and wait, receive, buffer
 ├─ WP19 match handlers (on)
 ├─ WP20 import: HAR and JMX         (format from WP17; engine not needed to convert)
 └─ WP21 Studio, inspector, agent     (format from WP17; live views after WP18/19)
```

WP17 lands every plan-format type and its schema first, so WP18 to WP21 can run in parallel.

## WP17 Transport, Connect, Send, Close

### Engine

- `crates/bt-engine/src/ws/`: `codec.rs` (frames, masking with `fastrand`, fragment
  assembly up to `maxMessageSize`, UTF-8 check on complete text messages, close codes),
  `handshake.rs` (key, `Sec-WebSocket-Accept` check with `sha1` + `base64`, protocol
  negotiation, 101 or rejection with status, headers and body), `session.rs` (writer, reader
  future, state, the one active wait), `mod.rs` (steps).
- Session registry on `User`: `RefCell<HashMap<Box<str>, Rc<Session>>>`. Kept across
  same-user iterations; closed (without disconnect samples) before variables reset for a new
  user and when the user ends, including on stop and on `Stop::Test`.
- Reader: on each complete application message, in this order: give it to the session's
  wait if it matches (WP18); offer it to the `on` handlers (WP19), which record it under
  their name when they have one; if neither took it, it is not ignored and `incomingName` is
  set, record a `Message` sample under that name. Ping gets a pong at once and nothing is
  recorded. Server close or error: one failed `Message` sample (named after the session)
  when `failOnDisconnect`, then the session is marked closed (its entry stays until a
  `wsClose` or `wsConnect`).
- Compression: offer `permessage-deflate` when `compression: true`, with
  `client_no_context_takeover` and `client_max_window_bits=10` so our deflater keeps no
  state between messages and stays small. The inflater must follow the server's window (up
  to 32 KiB) and keeps its context when the server does. Raw deflate via `flate2`, which the
  engine already uses. Accepting a server's parameters we did not offer fails the handshake.
  `maxMessageSize` applies to the inflated size, checked while inflating.
- Handshake sample: `Kind::Request`, method GET, URL shown as `http(s)://` with the original
  `ws(s)://` kept for the inspector, request and response headers, connect/TLS timings from
  `ConnectionInfo`. Reuse records a success without a handshake.
- Cookies from the user's jar on the handshake (`ws` as `http`, `wss` as `https`), Set-Cookie
  from 101 and rejections back into it. Headers: step, header profiles, `defaults.headers`,
  case-insensitive, closest wins, as requests already merge them.
- `at`: the session remembers when its connection opened; `wsSend` sleeps the rest of the
  offset with the user's interruptible pause, and sends at once if late.

### Done when

- The [Autobahn testsuite](https://github.com/crossbario/autobahn-testsuite) in client mode
  passes sections 1 to 7, 9, 12 and 13 (framing, pings, reserved bits, opcodes,
  fragmentation, UTF-8, close, limits, compression). Runs in CI as an ignored test.
- Engine tests against a local echo server (dev-dependency) for each row of WP17 in the
  table above, including proxy tunnel, client certificate, cookies both ways, rejected
  handshake with body, reuse/reconnect/fail, unexpected disconnect, oversize abort, filters.
- Benchmark: 10,000 idle `wss` sessions on one worker, memory per session reported next to
  the HTTP numbers in PLAN-NEXT; 1 KB echo round trips per second and CPU per message against
  Java BreakTest and k6 `ws`. Target: under 16 KB per idle `wss` session (TLS buffers dominate) and
  less CPU per message than k6. Measured again with `compression: true`, where the
  inflate window adds up to 32 KiB per session; the number is reported, not a target.

## WP18 Send and Wait, receive, buffer

- `wsSend.wait`: register the wait on the session before writing, so an immediate reply is
  caught. Conditions: `next`, `regex` (text only, find), `binary` (binary only, anywhere in
  the whole message, never across messages). Connect's `ignore` filters apply before
  matching; control frames never match. One wait per session: a second is an error on that
  step. The send timeout and the wait timeout are separate; unrelated messages do not reset
  the wait timeout; expiry fails the step and leaves the session open.
- The matched message becomes the step's response: `extract` and `assert` read it (body
  only; text as UTF-8, binary as bytes, so `contains` on hex and a byte-aware `binary`
  assertion are added), no `Message` sample is recorded for it, `onError` applies as for
  requests. Elapsed time: from start of send to the reply.
- `wsReceive`: the same wait without sending. `optional: true` records nothing on timeout.
- `buffer: n` on `wsConnect`: keep the last `n` unmatched messages (still subject to
  `maxMessageSize`); a wait looks there first. Default 0, which is Java BreakTest's behaviour
  ("previously received messages are not queued"). The JMX importer sets it for plugin plans.

### Done when

Tests: a reply sent before the write completes is caught; regex vs binary vs next; filters
before matching; ping never matches; wait timeout keeps the session; two concurrent waits on
one session fail the second; extract/assert on text and binary replies; buffer on and off.

## WP19 Match handlers

- Each `on` entry becomes a handler with a matcher, an optional `name`, a bounded queue (64
  messages, 4 MiB), the optional `save` and `extract`, and its steps. Handlers with none of
  `name`, steps, `save` or `extract` are dropped at compile time.
- A handler with a `name` records each message it matches as a successful `Message` sample
  under that name, at arrival, before it is queued. A handler with only a `name` is a way
  to count a kind of pushed message without doing anything with it.
- Started with the connection, as `background` branches named `<session> / <handler>` in
  the user's `Backgrounds`. A branch waits on its queue; for each message: set `save` (text
  unchanged, binary as lowercase hex), run `extract` on the message, run the steps once.
  Messages are handled in arrival order within a handler; handlers run beside each other and
  the main flow, and share the user's variables.
- The reader offers every application message to every handler, after the wait, regardless
  of `ignore` and of the wait consuming it (as Java BreakTest). A message any handler matched is
  not recorded under `incomingName`.
- Overflow: the handler stops and records one failed sample, status `WS_HANDLER_OVERFLOW`.
- Lifecycle mapped onto branch controls: `wsClose`, server disconnect and replacement by a
  reconnect use *stop* (the running block finishes, queued messages are dropped; a handler can
  close its own session); new-user iteration, user end and test stop use *cancel*. Handlers
  are `keep` across same-user iterations while their session lives; `ifExists: reuse` keeps
  the original handlers.
- Handler steps record with their own transaction scope; failures follow the branch's
  `onError: continue`. Scripts in a handler see `ws.message` (`{ session, type, text | hex }`).

### Done when

Java BreakTest's scenarios as engine tests: ping answered with pong; named handlers record
samples and unnamed ones do not; unmatched messages recorded only with `incomingName`; a regex handler saves and
extracts a page number used by a request; two handlers matching the same message both run;
order kept within a handler under a burst; overflow at 65 queued messages and at 4 MiB; a
handler closing its own session; handlers kept over same-user iterations and stopped at a
new user; a wait and a handler both receiving the same message.

## WP20 Import

### HAR (`bt-recorder`)

- `_webSocketMessages` (Chrome, and the BreakTest extension's capture): sessions named
  `websocket-1`, `websocket-2`, … in time order over the selected connections; `wsConnect`
  where the upgrade request sits; `Sec-WebSocket-Protocol` to `protocols`;
  `compression: true` when the recorded 101 accepted `permessage-deflate`;
  `Sec-WebSocket-Key`, `-Version`, `-Extensions` dropped.
- Each sent message (opcode 1 or 2) becomes `wsSend` with `at` = its time minus the
  connection's `startedDateTime`, including sends that fall into later transactions; binary
  from base64 to hex.
- Client-initiated close (the extension's close attribution) becomes `wsClose` at the
  initiation time, or the observed close time. Server or unknown closes, and stopping the
  recording, produce nothing.
- Received messages are written to the recording archive next to the plan, linked from the
  `wsConnect` step, for Studio's recorded-messages panel and for correlation. The note at
  `har.rs:378` goes away for WebSocket (SSE stays).

### JMX (`bt-import`)

| Element | Converts to |
|---|---|
| Java BreakTest `WebSocketConnectSampler` | `wsConnect`; `existingSessionAction`, `failOnDisconnect`, `textFilter`, `binaryFilter`, `maxMessageBytes`, `timeout`, header table. `countIncoming` on (Java BreakTest's default) sets `incomingName` to the connect's name plus ` message`, with a review note; off leaves it unset. `ignoreControlFrames` is dropped |
| Java BreakTest `WebSocketSendWaitSampler` | `wsSend`; `action`, `payload` + binary flag, `sendOffset`, `waitMode`, `responsePattern`, `responseBinary`, `waitTimeout`; child extractors and assertions as on requests |
| Java BreakTest `WebSocketCloseSampler` | `wsClose` |
| Java BreakTest `WebSocketMatchController` | an `on` entry of the Connect it sits under; `matchMode`, `matchValue`, `saveMessageVariable`; its element name becomes the handler's `name`; a Match elsewhere is reported (Java BreakTest never runs it) |
| Plugin `OpenWebSocketSampler` | `wsConnect`, session `default`, `buffer: 64` |
| Plugin `SingleWriteWebSocketSampler` | `wsSend` send only; its own URL fields opening a connection become a `wsConnect` before it |
| Plugin `SingleReadWebSocketSampler` | `wsReceive` (`next`), `optional` from its flag |
| Plugin `RequestResponseWebSocketSampler` | `wsSend` with `wait: { next: true }` |
| Plugin `CloseWebSocketSampler` | `wsClose` with its code |
| Plugin `PingPongSampler` | left out, noted under Ignored: ping/pong is handled in the background |
| Plugin `PingFrameFilter` | left out, noted under Ignored: control frames are never recorded or matched |
| Plugin `TextFrameFilter` / `BinaryFrameFilter` | `ignore` on the session, with a review note (the plugin filters per sampler) |

Property values with Java BreakTest's Base64 UTF-16 marker (control characters such as SignalR's
0x1E) are decoded. The registry entry at `registry.rs:58` moves these classes from
out of scope to converted.

### Done when

The corpus run converts every WebSocket element above; `docs/corpus-scoreboard.md` shows
them under Converted or Review; the converted plans pass `bt check`; the three Java BreakTest plans in
the corpus validate against a fixture server (see WP21's synthetic replay).

## WP21 Studio, inspector, agent

- Forms come from the schema; added by hand: a Text / Binary (hex) switch on payloads with a
  hex editor that accepts pasted rows; `on` handlers shown as children of their `wsConnect`
  in the outline, addable from its menu; palette entries for the four steps.
- Recorded messages panel on an imported `wsConnect`: time relative to connection start
  (three decimals), direction, type, text or hex with a manual override.
- Results and validation inspector: the handshake as a request, then frames of the session
  (direction, offset, type, size, preview); a Binary view (offset, 16 bytes of hex, ASCII)
  for WebSocket and HTTP bodies, capped at 64 KiB as Java BreakTest does.
- `bt-agent`: the plan-edit tools already work from the schema; add WebSocket message search
  (text, hex, ASCII) over the recording archive and exact-token correlation candidates from
  received messages, as Java BreakTest's AI Repair does. Binary protocols get no inferred decoder.

### Done when

An imported HAR with a SignalR session opens, shows its messages, runs in validation with
frames in the inspector, and the agent can add a ping handler to it.

## Answered 2026-11-12

1. Incoming-message names: not recorded by default; named `on` handlers record what they
   match under their name; `incomingName` on `wsConnect` records the rest.
2. Totals: messages get their own line (`Kind::Message`), not counted as requests.
3. permessage-deflate: in WP17.
4. JavaScript send API: not now.
5. Ping/pong: handled in the background, never measured; no ping step.
6. SSE: a separate plan after WebSocket, reusing WP19's handler design.
