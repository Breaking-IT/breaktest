#!/bin/bash
W=/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees
S=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m2
MAIN=$W/bt-bench-main/target/release/bt; PR80=$W/bt-bench-pr80/target/release/bt; CAND=$W/bt-bench-cand/target-cli/release/bt
MOCK=$W/bt-bench-cand/target/release/examples/mock_https; BENCH=$W/bt-bench-cand/target/release/examples/bench_target
OUT=$W/bt-benchmarks/benches/typescript/results; cd $W/bt-benchmarks
mixed() { # name baseline baseline-rev current
  $S/preflight.sh > $S/preflight-$1.txt || { echo "preflight failed for $1"; exit 1; }
  python3 benches/typescript/run.py --out $OUT/2026-12-04-m2-$1 --baseline $2 --baseline-revision $3 --binary $4 --server $MOCK --users 4000 --workers 4 --seconds 115 --ramp 26 --pairs 3 --cooldown 3 > $S/log-$1.txt 2>&1 || { echo "FAILED $1"; exit 1; }
  sleep 5; }
cheap() {
  $S/preflight.sh > $S/preflight-$1.txt || { echo "preflight failed for $1"; exit 1; }
  python3 benches/typescript/cheap.py --out $OUT/2026-12-04-m2-$1 --baseline $2 --baseline-revision $3 --binary $4 --server $BENCH --pairs 3 --cases native saturation --startup-runs 2 > $S/log-$1.txt 2>&1 || { echo "FAILED $1"; exit 1; }
  sleep 5; }
case "$1" in
 noise) mixed noise-mixed $CAND d5c7bdd6 $CAND; cheap noise-cheap $CAND d5c7bdd6 $CAND;;
 cmp) mixed main-vs-pr82-mixed $MAIN ca63a402 $CAND; mixed pr80-vs-pr82-mixed $PR80 f1bbce72 $CAND; cheap main-vs-pr82-cheap $MAIN ca63a402 $CAND;;
esac
echo CHAIN-DONE $1
