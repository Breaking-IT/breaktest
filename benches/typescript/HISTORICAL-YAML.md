# Historical YAML regression check — 2026-11-16

Compare identical YAML using the last main commit (`4c9f32169172bb390be95b28a23ffe213fe3a1a1`)
and the isolated migration (`2ffde0a7e17cfa097d9f2f34639b8f6c895c032b`). Both are locked,
optimized CLI builds. This comparison addresses shared native-code regressions that cannot
be detected by comparing YAML and TypeScript in the same binary.

| Five measured pairs after warmup | Cheap native HTTP | Mixed HTTPS |
| --- | ---: | ---: |
| Total successful requests across both binaries | 3,000,000 | 4,537,000 |
| Median CPU/request change, current vs baseline | +1.03% | -0.03% |
| Individual paired CPU changes | +4.76%, +1.03%, -0.27%, -5.76%, +8.44% | +5.07%, -0.47%, +1.57%, -3.24%, -12.80% |
| Median paired CPU change | +1.03% | -0.47% |

All completed primary runs passed their request-count and correctness audits. Mixed uses
HTTP/2 on both binaries, 4,000 users, four workers and the same 115-second deadline workload.
Cheap uses 1,000 users, two workers and 300 completed requests per user. Order alternates.
The ratio of group medians and median of paired ratios are distinct and both are reported.
The variation, particularly mixed's last pair, prevents interpreting these results as proof
of zero regression. There is no large consistent shared-path regression in these samples.

Mixed median average RSS increased from 444.99 to 447.06 MiB (+0.46%); median peak RSS from
470.48 to 472.78 MiB (+0.49%). Cheap median average RSS increased from 18.15 to 18.93 MiB.
This historical YAML check does not address TypeScript's additional memory cost.

Binary SHA-256:

- Baseline: `d15576b2d45475564205fd4e3ae3ad24f684b82c9e8f26621c523da808d88833`
- Isolated migration: `49effa2eb2881b24db6a187577d7e08cfc21b91add08bbc8134d7821d8faa614`

Raw evidence: [cheap](results/2026-11-16-head-yaml-ab-cheap/comparison.json),
[mixed](results/2026-11-16-head-yaml-ab-mixed/comparison.json). Each directory preserves
commands, metadata/digests, individual runs, CPU/RSS samples and fixture audits.
An optional hook/body/saturation follow-up was interrupted to prioritize the user-requested
Gatling comparison; its partial results are labelled and excluded from these conclusions.
