# BreakTest while six HTTPS requests per VU wait

The local peer held all 6,144 distinct HTTP/1.1 TLS sockets before sending any response.
Each of the 1,024 VUs also ran five 250 ms background sleep loops. Both the ordinary and
stack-logging runs returned 6,144 successful requests and 5,120 branch completions with
zero script errors or interruptions. The measurements below use the existing release
binary (SHA-256 `7dd4744fb45b5a67bcafbc3d9431a610ee82fd267907adb3fd1d16dd4e544259`)
on macOS 27.0.1 arm64, Apple M4 Pro. The workspace contained local engine changes.

In the ordinary run, macOS reported 286.6 MiB client RSS at the barrier, 273.5 MiB physical
footprint in vmmap, and 221.2 MiB of live malloc blocks in heap. vmmap reported 205.2 MiB
resident in Malloc Small regions and 41.1 MiB resident in App-Specific Tag 16. These are
different accounting views of the same process. The stack-logging run had 232.8 MiB of
live malloc blocks. The table shows mutually exclusive allocation stacks from that run.

| Live allocation stack or group | Calls | Live MiB |
|---|---:|---:|
| Boxed pending HTTP operation in `User::js_flow_inner` | 6,144 | 120.0 |
| rustls `DeframerVecBuffer::read` during TLS setup | 6,144 | 30.0 |
| Tokio task allocation for the VU | 1,024 | 12.0 |
| Allocation directly in `LeanConn::connect` | 6,144 | 7.5 |
| Two background execution/sleep allocation sites | 5,120 each | 8.125 |
| Serialized HTTP/1.1 request head | 6,144 | 3.75 |
| Tokio socket registration | 6,144 | 3.0 |
| All remaining malloc blocks, including TLS keys, certificates and runtime state | | 48.4 |

The largest call site requested 16,648 bytes (ARM64 `mov w0, #0x4108` immediately before
malloc at the sampled PC). The allocator used a 20 KiB block. At six pending requests per
VU that single site consumes 120 KiB per VU. This is a Rust async state machine. The peer
has not sent a response body at this point. Virtual reservations, such as V8's 128 MiB
Wasm table mapping, are excluded from the malloc table.

A separate release compiler layout dump of the working-tree engine showed an 8,152-byte
`request_with_hook` future and a 16,344-byte `Attempt::scope` wrapper. Its suspended
variant has space for both the 8,152-byte input and an 8,176-byte Tokio task-local future.
These are reserved slots in the state machine, even for a request taking the no-retry
arm of the enclosing future. Inside the HTTP client, `connect_h3` was 4,552 bytes of a
4,768-byte generic connect future. The direct and advertised HTTP/3 paths are reachable
from the common request code. Type layouts depend on build configuration.

## Prototype results

I rebuilt a baseline from the same working-tree source in a temporary directory, then
made two cumulative changes there. Every accepted control and stack-logging trial completed
all 6,144 requests and 5,120 branches. The first combined-prototype attempt encountered
request errors during concurrent compilation and was excluded before capture.

| Build | Allocator block per waiting HTTP request | Live malloc, ordinary run | Physical footprint, ordinary run |
|---|---:|---:|---:|
| Rebuilt baseline | 20 KiB | 221.1 MiB | 273.9 MiB |
| Return the Tokio retry-scope future directly | 10 KiB | 161.2 MiB | 225.2 MiB |
| Also box the two HTTP/3 connect calls | 6 KiB | 137.1 MiB | 197.0 MiB |

The first change turns `Attempt::scope` into a regular function returning
`impl Future<Output = F::Output>` from `ATTEMPT.scope(self, future)`. The second wraps
the two calls to `self.connect_h3(...)` in `Box::pin(...)` at the advertised and explicit
HTTP/3 connection sites. HTTP/3 pays an allocation at connection setup. HTTP/1.1 can
carry a smaller future throughout its wait. The combined build passed the six HTTP/3
and thirteen retry integration tests. HTTP/3 throughput and the new 1 GB VU limit were
not measured.

At this barrier the two changes removed exactly 84 MiB from the dominant allocation
site (14 KiB × 6,144). Total live malloc fell by 84.0 MiB and footprint fell by 76.9 MiB.
macOS paging varied across runs, so process RSS alone is a noisy comparison. The 30 MiB
TLS deframer is the next largest individual stack. Its 5 KiB block per session is already
small relative to the original request frame. A TLS-buffer change needs a separate profile
with partial records and realistic response bodies.

[Workload template](workload.ts.in) · [Profiling runner](profile_waiting.py) · [TLS peer](peer.mjs)
