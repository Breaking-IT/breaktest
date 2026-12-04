#!/usr/bin/env python3
"""Wait for the measured bt client (args contain --match), then record it with xctrace (or sample)
for --duration seconds starting --delay seconds after the client was first seen."""
import argparse, json, subprocess, sys, time

p = argparse.ArgumentParser()
p.add_argument('--match', required=True)       # e.g. pair-1-current/breaktest.config.ts
p.add_argument('--bin-suffix', default='/release/bt')
p.add_argument('--delay', type=float, required=True)
p.add_argument('--duration', type=int, required=True)
p.add_argument('--out', required=True)         # trace path (xctrace) or sample file
p.add_argument('--tool', choices=['xctrace', 'sample'], default='xctrace')
p.add_argument('--give-up', type=float, default=900)
a = p.parse_args()

def find():
    rows = subprocess.run(['ps', '-axo', 'pid=,etime=,args='], capture_output=True, text=True).stdout.splitlines()
    for r in rows:
        parts = r.split(None, 2)
        if len(parts) < 3: continue
        pid, etime, args = parts
        exe = args.split(' ', 1)[0]
        if a.match in args and exe.endswith(a.bin_suffix):
            return int(pid), etime
    return None

def etime_seconds(s):
    days = 0
    if '-' in s: d, s = s.split('-'); days = int(d)
    f = [int(x) for x in s.split(':')]
    while len(f) < 3: f.insert(0, 0)
    return days * 86400 + f[0] * 3600 + f[1] * 60 + f[2]

t0 = time.monotonic()
hit = None
while time.monotonic() - t0 < a.give_up:
    hit = find()
    if hit: break
    time.sleep(0.1)
if not hit:
    print('no client found', flush=True); sys.exit(2)
pid, et = hit
seen = time.monotonic()
age = etime_seconds(et)
start_est = seen - age   # etime has 1 s resolution; first-seen polling is 0.1 s, so age is 0 or 1
if age > 2: start_est = seen
target = start_est + a.delay
time.sleep(max(0, target - time.monotonic()))
began = time.monotonic()
wall_began = time.time()
if a.tool == 'xctrace':
    cmd = ['xctrace', 'record', '--template', 'Time Profiler', '--attach', str(pid), '--time-limit', f'{a.duration}s',
           '--output', a.out, '--no-prompt']
else:
    cmd = ['sample', str(pid), str(a.duration), '1', '-file', a.out]
r = subprocess.run(cmd, capture_output=True, text=True, timeout=a.duration + 120)
ended = time.monotonic()
alive = subprocess.run(['ps', '-p', str(pid)], capture_output=True).returncode == 0
info = {'pid': pid, 'cmd': cmd, 'clientAgeAtFirstSeenS': age, 'secondsAfterClientStartAtAttach': began - start_est,
        'secondsAfterClientStartAtEnd': ended - start_est, 'wallStart': wall_began, 'rc': r.returncode,
        'clientAliveAtEnd': alive, 'stdout': r.stdout[-2000:], 'stderr': r.stderr[-2000:]}
open(a.out + '.info.json', 'w').write(json.dumps(info, indent=2))
print(json.dumps(info), flush=True)
