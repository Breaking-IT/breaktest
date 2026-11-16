#!/usr/bin/env python3
"""Interleave unchanged workload runs of two BreakTest binaries; retain raw evidence."""
import argparse, json, pathlib, statistics, subprocess, sys
HERE = pathlib.Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument('--before', type=pathlib.Path, required=True)
parser.add_argument('--after', type=pathlib.Path, required=True)
parser.add_argument('--out', type=pathlib.Path, required=True)
parser.add_argument('--repeats', type=int, default=3)
parser.add_argument("--body-variants",type=int,default=1)
a = parser.parse_args()
if a.repeats < 1:
    parser.error('repeats must be positive')
out = a.out.resolve()
out.mkdir(parents=True, exist_ok=False)
records = []
for repetition in range(a.repeats):
    order = ('before', 'after') if repetition % 2 == 0 else ('after', 'before')
    for label in order:
        run_out = out / f'round-{repetition+1}-{label}'
        subprocess.run([sys.executable, str(HERE/'run.py'), '--out', str(run_out),
                        '--tools', 'bt', '--repeats', '1', '--report-rate-misses', '--body-variants',str(a.body_variants),'--bt-binary',
                        str(getattr(a, label).resolve())], check=True)
        record = json.loads((run_out/'runs.json').read_text())[0]
        record.update(variant=label, repetition=repetition+1)
        records.append(record)
        (out/'runs.json').write_text(json.dumps(records, indent=2))
keys = ['rps', 'steadyCpuPercent', 'avgCpuPercentDuringLoad', 'cpuMicrosecondsPerRequest',
        'peakCpuPercent', 'avgRssMiBDuringLoad', 'peakRssMiB', 'steadyRps']
medians = {label: {k: statistics.median(r[k] for r in records if r['variant']==label)
                  for k in keys} for label in ('before', 'after')}
reductions = {k: (1-medians['after'][k]/medians['before'][k])*100 for k in keys}
summary = dict(median=medians, reductionPercent=reductions)
(out/'summary.json').write_text(json.dumps(summary, indent=2))
print('COMPARISON '+json.dumps(summary), flush=True)
