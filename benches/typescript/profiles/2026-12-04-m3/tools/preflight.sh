#!/bin/bash
# prints running benchmark-related processes and port users; exits 1 if any benchmark process or port is busy
bad=0
ps -axo pid,etime,args | grep -E "release/bt |release/bt$|mock_https|bench_target|gatling|examples/" | grep -v -E "grep|preflight" && bad=1
for p in 18443 18080 18444; do lsof -nP -iTCP:$p -sTCP:LISTEN 2>/dev/null | grep -v WARN | grep -q . && { echo "port $p busy"; bad=1; }; done
echo "other bt processes (owner's):"; ps -axo pid,etime,args | grep -E "debug/bt|bt-studio" | grep -v grep | cut -c1-160
exit $bad
