# Offering AES-128-GCM first on mixed HTTPS/2 traffic

On macOS arm64, offering TLS_AES_128_GCM_SHA256 first reduced client instructions per request by 4.20% across five paired comparisons. Median client CPU time fell 1.49%, with two pairs showing small increases. Median p99 stayed the same for all 26 request names at whole-millisecond resolution.

| Client metric per request | AES-256 median | AES-128 median | Median paired change | Paired range |
|---|---:|---:|---:|---:|
| Instructions | 415,955 | 398,838 | −4.20% | −4.28% to −3.88% |
| CPU time | 92.32 µs | 90.95 µs | −1.49% | −2.28% to +0.90% |
| Cycles | 178,763 | 176,468 | −1.79% | −2.04% to +1.07% |

The integration baseline (84ea7b92) includes the idle HTTP/2 buffer optimization. The candidate (f0d645c0) adds a regression test and moves AES-128-GCM to the front of the TLS 1.3 client offer. The remaining suites retain their relative order. This experiment covers the cipher preference component of a Chrome-like profile.

The mixed TypeScript workload used 4,000 users, four workers and the same loopback HTTPS/2 server. After one warmup per build, run order alternated across five pairs. Each measured run used a 15-second ramp and a 65-second workload deadline. All 2,870,049 requests passed the protocol, count and error audits. This paced workload measures client cost at comparable request volume. Maximum throughput remains unmeasured.

A loopback capture of TLS ServerHello messages during the ten measured client runs counted 20,000 selections of 0x1302 (AES-256-GCM) on the baseline and 20,000 of 0x1301 (AES-128-GCM) on the candidate. A server that selects AES-256 under both offer orders will continue using that suite.

[Negotiated suites](negotiated-suites.json) · [Per-pair metrics](m2-pairs.json) · [Latency by request name](comparison.json) · [Run records and audits](runs.json)
