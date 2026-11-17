#!/bin/bash
# usage: workers.sh <label> <plan-template> <ext> [bt args...]   ; replaces the deadline with now+95s
B=$(dirname $0); cd $B
LABEL=$1; SRC=$2; EXT=$3; shift 3
BIN=/Users/jvangaalen/git/breakingit/typescript-steering-safety-20261116/binaries
(BENCH_HTTP_VERSION=2 ${MOCK:-$BIN/mock_https} 18443 mixed2/payload.gz mixed2/small.gz mixed2/tiny.gz - mixed2/assets.json > mock.log 2>&1 & echo $! > mock.pid); sleep 1
NOW=$(python3 -c "import time;print(int((time.time()+95)*1000))")
mkdir -p w-$LABEL
if [ "$EXT" = ts ]; then sed -E "s/const deadline = [0-9]+/const deadline = $NOW/" $SRC > w-$LABEL/breaktest.config.ts; PLAN=w-$LABEL/breaktest.config.ts; else sed -E "s/Date.now\(\) >= [0-9]+/Date.now() >= $NOW/g" $SRC > w-$LABEL/plan.yaml; PLAN=w-$LABEL/plan.yaml; fi
OUT=$( { /usr/bin/time -l ${BT:-./bt-site5} $FMT run $PLAN --test many --insecure --quiet $EXTRA "$@" > w-$LABEL/out.jsonl; } 2>&1 )
kill $(cat mock.pid)
python3 - "$OUT" "$LABEL" w-$LABEL/out.jsonl <<'PY'
import sys,json,re
t=sys.argv[1]; m=re.search(r'([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys',t); real,user,sy=map(float,m.groups())
rss=int(re.search(r'(\d+)\s+maximum resident',t).group(1))/1048576
req=err=0
for l in open(sys.argv[3]):
    try: v=json.loads(l)
    except: continue
    if v.get('type')=='summary': req=v.get('requests',0); err=v.get('errors',0)
print(f"{sys.argv[2]:16s} req={req} err={err} real={real:.1f}s cpu={user+sy:.1f}s (user {user:.1f} sys {sy:.1f})  {1e6*(user+sy)/max(req,1):.1f} us/req  peak rss={rss:.0f}MiB")
PY
