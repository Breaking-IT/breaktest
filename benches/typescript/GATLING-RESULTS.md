# TypeScript versus Gatling — 2026-11-16

**Decision: the 20% CPU advantage is not established across both workloads.** Mixed HTTPS
median CPU meets the numerical target, with substantial paired variation. Cheap HTTP
fails the steady CPU target: TypeScript uses 5.9% more CPU per request than Gatling.
Whole-process totals alone would incorrectly suggest both cases clear the target.

Five alternating measured pairs per case, after a warmup pair: **7,160,000 successful
requests, zero client failures and zero fixture audit failures**. Including warmups:
7,776,000 requests. The release TypeScript binary is unchanged from the isolated build
of `2ffde0a7e17cfa097d9f2f34639b8f6c895c032b`; no runtime optimizations were made for this run.
Gatling is 3.14.3 on OpenJDK 27. Hardware: Apple M4 Pro, 14 logical cores, 48 GiB RAM,
macOS 27.0.1 ARM64. This is local evidence, not acceptance for the required Linux
x86-64/ARM targets.

## CPU per successful request

| Workload / median metric | TypeScript (µs) | Gatling (µs) | TypeScript vs Gatling |
| --- | ---: | ---: | ---: |
| Mixed HTTPS, whole process | 107.22 | 161.89 | -33.8% |
| Mixed HTTPS, steady | 104.38 | 137.55 | -24.1% |
| Cheap HTTP, whole process | 36.46 | 51.69 | -29.5% |
| Cheap HTTP, steady | 34.47 | 32.55 | +5.9% |

Whole-process CPU includes startup and shutdown. Steady CPU uses interpolated process CPU
and server request counters within the predeclared windows. See the [method](GATLING-CPU.md).
The benchmark fixes completed request counts; it does not compare unlike deadline cutoffs.
No per-request result writer is enabled for either engine. Request checks and external
zero-failure/count/protocol/content audits remain enabled.

## Paired variation and decision

Each percentage below is the TS CPU/request reduction within one alternating pair.

| Case | Whole-process reductions, pairs 1–5 | Steady reductions, pairs 1–5 |
| --- | --- | --- |
| mixed | +34.3%; +24.0%; +25.2%; +50.6%; +38.2% | +23.6%; +10.7%; +13.9%; +51.3%; +26.8% |
| cheap | +26.3%; +25.6%; +30.5%; +35.9%; +31.7% | -12.0%; -9.3%; -1.8%; +8.8%; -5.0% |

The mixed median clears 20%, but two paired steady comparisons do not. The harness used a
prospectively documented conservative automatic-pass rule: both CPU medians and every
paired ratio must clear 20%. Mixed therefore has **median target met, repeatability
inconclusive** rather than an unqualified pass. Cheap has **steady target not met**; none
of its steady pairs achieved a 20% advantage. The overall CPU gate remains open.

Background macOS storage/indexing work and other desktop processes were present. Start and
mid-run process snapshots are preserved. These are possible sources of variability, not
proof of its cause. No pair was discarded or rerun based on its performance. Agent builds
and other controlled benchmarks were excluded. There were no clock-discontinuity failures.

## Throughput and memory

| Median | Mixed TS | Mixed Gatling | Cheap TS | Cheap Gatling |
| --- | ---: | ---: | ---: | ---: |
| Steady requests/s | 3,999.8 | 3,999.9 | 9,814.8 | 9,932.6 |
| Average load RSS, MiB | 525.7 | 632.8 | 133.8 | 271.6 |
| Peak RSS, MiB | 661.6 | 793.5 | 192.2 | 347.5 |

These are paced operating points, not maximum throughput. Cheap TS achieved about 1.2%
less steady throughput than Gatling; all fixed request counts still completed. RSS averages
cover the observed load, including ramp/drain, and are not identical to the CPU steady window.
The lower RSS versus Gatling does not waive the separate YAML-relative memory gate.

## Follow-up and ownership

The four proposed runtime cost reductions have been source-reviewed, **not implemented or
individually profiled**. Start attribution with cheap requests before selecting a bounded
optimization; preserve execution contracts and measure each change. The experiment plan is
[here](../../docs/typescript/RUNTIME-COST-EXPERIMENTS.md). These results do not justify
declaring all CPU work deferred or advancing Gate 2 wholesale.

Claude owns the substantial-recording Studio gate and `apps/studio/**` in its separate
worktree. Codex owns engine, declarations and benchmarks. The controlled measurement window
is complete; its client, fixture and harness processes have exited.

Raw evidence: [comparison](results/2026-11-16-gatling-cpu/comparison.json),
[individual runs](results/2026-11-16-gatling-cpu/runs.json),
[provenance and hashes](results/2026-11-16-gatling-cpu/metadata.json). Commands, raw CPU/RSS
samples, OS usage and audits are retained per run. The separate
[historical YAML check](HISTORICAL-YAML.md) found no large consistent shared-path regression.
