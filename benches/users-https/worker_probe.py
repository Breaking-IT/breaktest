#!/usr/bin/env python3
"""Explore worker counts on an unchanged workload; no default is changed."""
import argparse,json,pathlib,statistics,subprocess,sys
HERE=pathlib.Path(__file__).resolve().parent
p=argparse.ArgumentParser();p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--repeats',type=int,default=2);a=p.parse_args()
out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);records=[]
for repetition in range(a.repeats):
 variants=[('default',None),('one',1),('four',4)]
 variants=variants[repetition % 3:]+variants[:repetition % 3]
 for label,workers in variants:
  dest=out/f'round-{repetition+1}-{label}'
  cmd=[sys.executable,str(HERE/'run.py'),'--out',str(dest),'--tools','bt','--repeats','1']
  if workers is not None:cmd+=['--bt-workers',str(workers)]
  subprocess.run(cmd,check=True)
  row=json.loads((dest/'runs.json').read_text())[0];row.update(variant=label,repetition=repetition+1)
  records.append(row);(out/'runs.json').write_text(json.dumps(records,indent=2))
keys=['steadyCpuPercent','cpuMicrosecondsPerRequest','rps','avgRssMiBDuringLoad','peakRssMiB']
summary={label:{k:statistics.median(r[k] for r in records if r['variant']==label) for k in keys} for label in ['default','one','four']}
(out/'summary.json').write_text(json.dumps(summary,indent=2));print('WORKERS '+json.dumps(summary))
