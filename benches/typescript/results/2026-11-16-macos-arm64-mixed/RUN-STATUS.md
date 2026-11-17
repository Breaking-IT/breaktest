# Pre-optimization evidence: intentionally stopped after one pair

The configured five-pair run was paused after one complete measured pair, following both
warmups. No requests were interrupted by the pause. All four completed runs passed the
server/protocol audits. The source snapshot and binary hashes describe the pre-optimization
implementation with strong per-invocation response retention.

The first pair showed TS CPU/request +29.9% and average RSS +90.7% relative to YAML. This
triggered response-handle reclamation/shared-prototype work. These are one-pair exploratory
results, not the final five-pair acceptance comparison. `runs.json` contains only completed
runs; the absence of `comparison.json` is intentional. The subsequent optimized build must
be measured into a different directory and must not be pooled with these results.
