#!/usr/bin/env python3
"""Per-run values and paired differences from a run.py / cheap.py --out directory (card M2).
usage: m2_pairs.py DIR [case]   (case is needed for cheap.py output: native or saturation)
Paired difference of pair i = 100 * (current_i / baseline_i - 1) in percent."""
import json, pathlib, statistics, sys
METRICS=['cpuUsPerRequest','instructionsPerRequest','cyclesPerRequest','averageRssMiB','peakRssMiB']
def main():
    d=pathlib.Path(sys.argv[1]);case=sys.argv[2] if len(sys.argv)>2 else None
    runs=[r for r in json.loads((d/'runs.json').read_text()) if not r['warmup'] and (case is None or r['case']==case)]
    by={}
    for r in runs:by.setdefault(r['index'],{})[r['kind']]=r
    idx=sorted(by)
    print(f'{d.name} {case or ""} pairs={len(idx)}')
    out={}
    for m in METRICS:
        base=[by[i]['baseline'][m] for i in idx];cur=[by[i]['current'][m] for i in idx]
        diff=[100*(c/b-1) for b,c in zip(base,cur)]
        out[m]={'baseline':base,'current':cur,'diffPercent':diff}
        sd=statistics.stdev(diff) if len(diff)>1 else float('nan')
        print(f'{m:24s} base '+' '.join(f'{v:12.4g}' for v in base)+' | cur '+' '.join(f'{v:12.4g}' for v in cur)+' | diff% '+' '.join(f'{v:+6.2f}' for v in diff)+f' | median {statistics.median(diff):+.2f} mean {statistics.mean(diff):+.2f} sd {sd:.2f} range {max(diff)-min(diff):.2f}')
    print('order of runs (first measured in pair): '+', '.join(f'{i}:{"baseline" if i%2 else "current"}' for i in idx))
    (d/('m2-pairs'+(f'-{case}' if case else '')+'.json')).write_text(json.dumps(out,indent=2))
main()
