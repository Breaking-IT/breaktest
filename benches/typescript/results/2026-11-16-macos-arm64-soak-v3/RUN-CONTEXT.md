# Guarded retention soak

Command:

```sh
caffeinate -i python3 benches/typescript/cheap.py --out benches/typescript/results/2026-11-16-macos-arm64-soak-v3 --cases --startup-runs 0 --soak-seconds 1800 --soak-kind typescript --users 1000 --workers 2
```

Temporary idle-sleep prevention is scoped to the harness lifetime. No permanent power
settings changed. The harness rejects a wall/monotonic clock gap greater than five seconds.
The final run record retains both elapsed values for independent checking.

This is a TypeScript-only retained-body/dynamic-URL soak. It completes exactly 18,000,000
requests, using 100 ms pacing per user and a two-second ramp. A later safety deadline
allows finite iterations to drain. Compare median RSS in active seconds 60–660 with the
actual final 600 seconds. The measured elapsed load can slightly exceed 30 minutes due
to per-iteration scheduling overhead; no forced deadline cancellation is accepted.
