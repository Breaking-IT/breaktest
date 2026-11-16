import pathlib,json,re,datetime,subprocess,statistics,hashlib
root=pathlib.Path(__file__).resolve().parents[2]
out=root/'results/2026-11-16-tls-memory-ab'
runs=json.loads((out/'runs.json').read_text());assert len(runs)==6
power=subprocess.check_output(['pmset','-g','log'],text=True,errors='replace')
events=[]
for line in power.splitlines():
 if re.search(r'^.{25}\s+(Sleep|Wake|DarkWake)\s',line):
  try: stamp=datetime.datetime.strptime(line[:25],'%Y-%m-%d %H:%M:%S %z').timestamp()
  except ValueError:continue
  events.append((stamp,line))
audit=[];hashes=[]
for r in runs:
 d=out/f"round-{r['repetition']}-{r['variant']}"
 assert r['errors']==r['auditErrors']==0 and r['requests']==r['served']
 assert r['maxUsers']==r['auditedUsers']==4000 and r['clientConnections']==40000
 assert not r['problems'] and not r['loadWarnings']
 assert abs(r['steadyEnd']-r['steadyStart']-52)<.01
 samples=json.loads((d/'run-1-bt-samples.json').read_text())
 r['steadyRssMiB']=statistics.mean(s['rssMiB'] for s in samples if r['steadyStart']<=s['t']<=r['steadyEnd'])
 start=(d/'run-1-bt.stdout').stat().st_birthtime;end=(d/'run-1-bt-samples.json').stat().st_mtime
 sleep=[line for t,line in events if start<=t<=end]
 def pages(key,s):return int(re.search(r'^'+key+r':\s+(\d+)',s,re.M)[1])
 audit.append(dict(variant=r['variant'],repetition=r['repetition'],startEpoch=start,endEpoch=end,sleepEvents=sleep,swapinPages=pages('Swapins',r['memoryAfter'])-pages('Swapins',r['memoryBefore']),swapoutPages=pages('Swapouts',r['memoryAfter'])-pages('Swapouts',r['memoryBefore'])))
 assert not sleep
 h={p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in [d/'source-plan.yaml',d/'payload.gz',d/'small.gz',d/'tiny.gz',*sorted(d.glob('asset-*.bin'))]}
 hashes.append(h)
assert all(h==hashes[0] for h in hashes)
(out/'audit.json').write_text(json.dumps(dict(runs=audit,identicalWorkloadHashes=hashes[0],totalRequests=sum(r['requests'] for r in runs)),indent=2))
for r in runs:r['steadyCpuMicrosecondsPerRequest']=r['steadyCpuPercent']*10000/r['steadyRps']
keys=['steadyRssMiB','steadyCpuPercent','steadyRps','avgCpuPercentDuringLoad','peakCpuPercent','cpuMicrosecondsPerRequest','steadyCpuMicrosecondsPerRequest','avgRssMiBDuringLoad','peakRssMiB']
med={v:{k:statistics.median(r[k] for r in runs if r['variant']==v) for k in keys} for v in ['before','after']}
pairs=[]
for n in range(1,4):
 b=next(r for r in runs if r['variant']=='before' and r['repetition']==n);a=next(r for r in runs if r['variant']=='after' and r['repetition']==n)
 pairs.append(dict(round=n,beforeCpu=b['steadyCpuPercent'],afterCpu=a['steadyCpuPercent'],reductionPercent=(1-a['steadyCpuPercent']/b['steadyCpuPercent'])*100, beforeRssMiB=b['avgRssMiBDuringLoad'], afterRssMiB=a['avgRssMiBDuringLoad'], rssReductionPercent=(1-a['avgRssMiBDuringLoad']/b['avgRssMiBDuringLoad'])*100))
result=dict(median=med,reductionPercent={k:(1-med['after'][k]/med['before'][k])*100 for k in keys},pairs=pairs)
(out/'analysis.json').write_text(json.dumps(result,indent=2));print(json.dumps(result,indent=2));print(json.dumps(audit,indent=2))
