#!/bin/bash
W=/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees
S=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m3
mkdir -p $S/cheap
python3 $S/watch_attach.py --match native-1-current/breaktest.config.ts --delay 5 --duration 20 --out $S/cheap/cpu.trace > $S/cheap/watch.log 2>&1 &
cd $W/bt-benchmarks
python3 benches/typescript/cheap.py --out $W/bt-benchmarks/benches/typescript/results/2026-12-04-m3-cheap \
  --binary $W/bt-bench-cand/target-prof/release/bt --server $W/bt-bench-cand/target/release/examples/bench_target \
  --pairs 1 --cases native --startup-runs 0 > $S/cheap/harness.log 2>&1
echo HARNESS-EXIT $? >> $S/cheap/harness.log
wait
echo ALL-DONE >> $S/cheap/harness.log
