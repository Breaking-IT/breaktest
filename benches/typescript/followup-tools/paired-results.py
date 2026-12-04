"""Summarize within-block comparisons, excluding warmup and requiring the requested variants."""
import json, pathlib, statistics, sys
d=pathlib.Path(sys.argv[1])
rows=[r for r in json.loads((d/'runs.json').read_text()) if not r['warmup']]
kinds={r['kind'] for r in rows}
comparisons=([('control','pr89'),('main','pr89'),('main','control'),('pr89','url')] if 'pr89' in kinds else [('baseline','current')])
for a,b in comparisons:
  by_index={}
  for r in rows:
    if r['kind'] not in (a,b): continue
    by_index.setdefault(r['index'],{})[r['kind']]=r
  pairs=[p for p in by_index.values() if set(p)=={a,b}]
  if not pairs: continue
  print(a,b,'pairs',len(pairs))
  for metric in ('instructionsPerRequest','cpuUsPerRequest','averageRssMiB','peakRssMiB'):
    changes=[100*(p[b][metric]/p[a][metric]-1) for p in pairs]
    print(metric, '%.2f to %.2f' % tuple(statistics.median(p[k][metric] for p in pairs) for k in (a,b)),
          'median %+.2f%% (range %+.2f to %+.2f)' % (statistics.median(changes),min(changes),max(changes)))
