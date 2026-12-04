"""Normalize per-worker connection polls and process-wide kqueue counts by audited requests."""
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
for row in json.loads((root / 'runs.json').read_text()):
    if row['warmup']:
        continue
    tag = f"pair-{row['index']}-{row['kind']}"
    n = row['requests']
    totals = [0] * 6
    polls = 0
    groups = {}
    for line in (root / tag / 'stderr.txt').read_text().splitlines():
        if line.startswith('BENCH_H2_POLLS '):
            polls += int(line.split()[1])
        if line.startswith('BENCH_KEVENT '):
            _, group, *counts = line.split()
            nums = list(map(int, counts))
            groups[int(group)] = nums
            totals = [x+y for x,y in zip(totals,nums)]
    assert polls and len(groups)==3
    print(tag, json.dumps({
        'pollsPerRequest': polls/n, 'keventsPerRequest':totals[0]/n,
        'registrationsPerRequest':groups[0][0]/n,'nonblockingPerRequest':groups[1][0]/n,
        'blockingPerRequest':groups[2][0]/n, 'emptyBlockingPerRequest':groups[2][1]/n,
        'readEventsPerRequest':totals[3]/n,'writeEventsPerRequest':totals[4]/n
    }))
