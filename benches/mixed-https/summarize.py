#!/usr/bin/env python3
"""Aggregate accepted runs, retaining provenance and excluding validation failures."""
import argparse,json,pathlib,statistics
p=argparse.ArgumentParser();p.add_argument('directories',type=pathlib.Path,nargs='+');p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--exclude',action='append',default=[]);p.add_argument('--include-rate-misses',action='store_true');p.add_argument('--tools',default='bt,k6,gatling,locust,jmeter');a=p.parse_args()
records=[];rejected=[]
for directory in a.directories:
 for run in json.loads((directory/'runs.json').read_text()):
  run=run | {'sourceDirectory':str(directory.resolve())}
  run['steadyCpuMicrosecondsPerRequest']=run['steadyCpuPercent']*10000/run['steadyRps']
  if directory.name+'/'+run['tag'] in a.exclude: run['problems']=run['problems']+['superseded configuration or binary (explicit exclusion)']
  if a.include_rate_misses:
   rate=[v for v in run['problems'] if v.startswith(('cycle RPS','unstable complete-cycle throughput'))]
   run['loadWarnings']=run.get('loadWarnings',[])+rate
   run['problems']=[v for v in run['problems'] if v not in rate]
  (rejected if run['problems'] else records).append(run)
tools=a.tools.split(',')
keys=['rps','steadyRps','avgCpuPercentDuringLoad','steadyCpuPercent','peakCpuPercent','cpuMicrosecondsPerRequest','avgRssMiBDuringLoad','peakRssMiB','steadyCpuMicrosecondsPerRequest','clientConnections']
median={}
for tool in tools:
 rows=[r for r in records if r['tool']==tool]
 assert len(rows)==3,(tool,len(rows))
 assert all(r['requests']==r['served'] and r['errors']==r['auditErrors']==0 and r['maxUsers']==r['auditedUsers']==4000 and 4000<=r['clientConnections']<=96000 and len(r['steadyRpsCycles'])==2 for r in rows)
 for r in rows:
  if r.get('httpVersion')=='2':
   assert r['h2Requests']==r['requests'] and r['h1Requests']==0 and r['dataConnections']==4000
 median[tool]={k:statistics.median(r[k] for r in rows) for k in keys}
a.out.mkdir(exist_ok=False)
(a.out/'runs.json').write_text(json.dumps(records,indent=2))
(a.out/'summary.json').write_text(json.dumps({'median':median,'rejectedRuns':[{'sourceDirectory':r['sourceDirectory'],'tag':r['tag'],'problems':r['problems']} for r in rejected]},indent=2))
labels={'bt':'BreakTest Rust','k6':'k6','gatling':'Gatling','locust':'Locust','jmeter':'BreakTest JMeter fork'}
formats=[('Full-run requests/s','rps',0),('Steady requests/s','steadyRps',0),('Average CPU during load','avgCpuPercentDuringLoad',1),('Steady CPU (52 s window)','steadyCpuPercent',1),('Peak CPU','peakCpuPercent',1),('CPU µs/request, full run','cpuMicrosecondsPerRequest',0),('CPU µs/request, steady','steadyCpuMicrosecondsPerRequest',0),('Average memory, MiB','avgRssMiBDuringLoad',0),('Peak memory, MiB','peakRssMiB',0),('Client TLS connections','clientConnections',0)]
lines=['| Median of 3 measured runs | '+' | '.join(labels[t] for t in tools)+' |','| --- | '+ ' | '.join(['---:']*len(tools))+' |']
for title,key,digits in formats:
 vals=[f'{median[t][key]:,.{digits}f}'+('%' if 'CpuPercent' in key else '') for t in tools]
 lines.append('| '+title+' | '+' | '.join(vals)+' |')
(a.out/'table.md').write_text('\n'.join(lines)+'\n');print('\n'.join(lines))
