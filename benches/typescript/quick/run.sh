#!/bin/bash
# usage: run.sh <bt binary> <project dir or breaktest.config.ts> [label]  -> prints cpu µs/request
# e.g. run.sh target/release/bt plans/cheap-fixed.ts cheap
BT=$1; PLAN=$2
OUT=$( { /usr/bin/time -l $BT --format json run $PLAN --test many --workers 2 --quiet > /tmp/claude-501/bt-cpu-out.jsonl; } 2>&1 )
python3 - "$OUT" "$3" <<'PY'
import sys,json,re
t=sys.argv[1]
m=re.search(r'([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys',t); real,user,sy=map(float,m.groups())
rss=int(re.search(r'(\d+)\s+maximum resident',t).group(1))/1048576
req=err=0
for l in open('/tmp/claude-501/bt-cpu-out.jsonl'):
    try: v=json.loads(l)
    except: continue
    if v.get('type')=='summary': req=v.get('requests',0); err=v.get('errors',0)
print(f"{sys.argv[2]:14s} req={req} err={err} real={real:.2f}s cpu={user+sy:.2f}s  {1e6*(user+sy)/max(req,1):.2f} us/req  {req/real:,.0f} req/s  rss={rss:.0f}MiB")
PY
