#!/bin/bash
W=/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees
S=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m3
mkdir -p $S/mixed
python3 $S/watch_attach.py --match pair-1-current/breaktest.config.ts --delay 55 --duration 52 --out $S/mixed/cpu.trace > $S/mixed/watch.log 2>&1 &
cd $W/bt-benchmarks
python3 benches/typescript/run.py --out $W/bt-benchmarks/benches/typescript/results/2026-12-04-m3-mixed \
  --binary $W/bt-bench-cand/target-prof/release/bt --server $W/bt-bench-cand/target/release/examples/mock_https \
  --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 1 --cooldown 3 > $S/mixed/harness.log 2>&1
echo HARNESS-EXIT $? >> $S/mixed/harness.log
wait
echo ALL-DONE >> $S/mixed/harness.log
