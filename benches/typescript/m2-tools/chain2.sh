#!/bin/bash
W=/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees
S=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m2
MOCK=$W/bt-bench-cand/target/release/examples/mock_https; BENCH=$W/bt-bench-cand/target/release/examples/bench_target
OUT=$W/bt-benchmarks/benches/typescript/results; cd $W/bt-benchmarks
for n in main pr80 pr82; do
  $S/preflight.sh > $S/preflight-sc-$n-mixed.txt || { echo "preflight failed"; exit 1; }
  python3 benches/typescript/run.py --out $OUT/2026-12-04-m2-syscalls-$n-mixed --binary $S/wrap-$n-mixed.sh --server $MOCK --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3 > $S/log-sc-$n-mixed.txt 2>&1 || { echo "FAILED $n mixed"; exit 1; }
  sleep 5
done
for n in main pr82; do
  $S/preflight.sh > $S/preflight-sc-$n-cheap.txt || { echo "preflight failed"; exit 1; }
  python3 benches/typescript/cheap.py --out $OUT/2026-12-04-m2-syscalls-$n-cheap --binary $S/wrap-$n-cheap.sh --server $BENCH --pairs 1 --cases native --startup-runs 0 > $S/log-sc-$n-cheap.txt 2>&1 || { echo "FAILED $n cheap"; exit 1; }
  sleep 5
done
echo CHAIN-DONE sc
