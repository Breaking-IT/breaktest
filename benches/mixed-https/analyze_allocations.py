#!/usr/bin/env python3
"""Summarize live allocation stacks from macOS malloc_history -allBySize.

VM allocations may also appear in the input; totals here specifically identify
rustls DeframerVecBuffer stacks rather than treating all entries as heap RSS.
"""
import json, pathlib, re, sys
path = pathlib.Path(sys.argv[1])
rows = []
for line in path.read_text().splitlines():
    match = re.match(r'(\d+) calls? for (\d+) bytes: (.*)', line)
    if not match:
        continue
    count, size, stack = match.groups()
    rows.append({'count': int(count), 'bytes': int(size),
                 'tail': stack.split(' | ')[-5:],
                 'deframer': 'DeframerVecBuffer' in stack})
result = {'topStacks': rows[:20],
          'deframerLiveBytes': sum(r['bytes'] for r in rows if r['deframer']),
          'deframerLiveAllocations': sum(r['count'] for r in rows if r['deframer'])}
(path.parent/'allocation-summary.json').write_text(json.dumps(result, indent=2))
print(json.dumps({k: v for k, v in result.items() if k != 'topStacks'}, indent=2))
