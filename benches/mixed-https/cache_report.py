#!/usr/bin/env python3
"""Validate final cache experiments and summarize steady-state and full-run metrics."""
import json,pathlib,statistics
HERE=pathlib.Path(__file__).resolve().parent
keys=['steadyCpuPercent','avgCpuPercentDuringLoad','cpuMicrosecondsPerRequest','steadyRps','rps','avgRssMiBDuringLoad','peakRssMiB','peakCpuPercent']
report={}
for workload in ['repeated','varying']:
 folder=HERE/'results'/('gzip-cache-final-'+workload)
 runs=json.loads((folder/'runs.json').read_text())
 assert len(runs)==6
 for run in runs:
  assert not run['problems']
  assert run['errors']==run['auditErrors']==0
  assert run['requests']==run['served']
  assert run['maxUsers']==run['clientConnections']==4000
  assert all(run['routeCounts'])
  if workload=='varying': assert run['variantRequests']==run['routeCounts'][0]+run['routeCounts'][3]
 medians={variant:{key:statistics.median(r[key] for r in runs if r['variant']==variant) for key in keys} for variant in ['before','after']}
 report[workload]={'median':medians,'steadyCpuReductionPercent':100*(1-medians['after']['steadyCpuPercent']/medians['before']['steadyCpuPercent']),
                   'totalRequests':sum(r['requests'] for r in runs),
                   'pairs':[{'pair':i,**{v:next(r['steadyCpuPercent'] for r in runs if r['variant']==v and r['repetition']==i) for v in ['before','after']}} for i in [1,2,3]]}
 profile=HERE/'profiles/gzip-cache-final/analysis.json'
 if profile.exists():report['profile']=json.loads(profile.read_text())
out=HERE/'results/gzip-cache-final-summary.json';out.write_text(json.dumps(report,indent=2))
print(json.dumps({w:{'beforeSteady':report[w]['median']['before']['steadyCpuPercent'],'afterSteady':report[w]['median']['after']['steadyCpuPercent'],'reduction':report[w]['steadyCpuReductionPercent']} for w in ['repeated','varying']},indent=2))
