#!/usr/bin/env python3
"""Validate the measured HTTP/2 comparison and audit macOS sleep/swap evidence."""
import argparse, datetime, hashlib, json, pathlib, re, subprocess
p=argparse.ArgumentParser();p.add_argument('directory',type=pathlib.Path);a=p.parse_args()
root=a.directory.resolve();runs=json.loads((root/'runs.json').read_text())
assert len(runs)==12
assert all(sum(r['tool']==t for r in runs)==3 for t in ('bt','k6','gatling','jmeter'))
power=subprocess.check_output(['pmset','-g','log'],text=True,errors='replace')
events=[]
for line in power.splitlines():
 if re.search(r'^.{25}\s+(Sleep|Wake|DarkWake)\s',line):
  events.append((datetime.datetime.strptime(line[:25],'%Y-%m-%d %H:%M:%S %z').timestamp(),line))
results=[]
for r in runs:
 source=pathlib.Path(r.get('sourceDirectory',root))
 assert r['errors']==r['auditErrors']==0 and r['requests']==r['served']==r['h2Requests'] and r['h1Requests']==0
 assert r['dataConnections']==r['clientConnections']==r['maxUsers']==r['auditedUsers']==4000
 assert not r['problems'] and abs(r['steadyEnd']-r['steadyStart']-52)<.001
 assert len(r['steadyRpsCycles'])==2 and all(r['routeCounts'])
 start=(source/(r['tag']+'.stdout')).stat().st_birthtime
 end=(source/(r['tag']+'-samples.json')).stat().st_mtime
 sleep=[line for t,line in events if start<=t<=end]
 def counter(k,s):return int(re.search('^'+k+r':\s+(\d+)',s,re.M)[1])
 result={'tool':r['tool'],'tag':r['tag'],'startEpoch':start,'endEpoch':end,'sleepEvents':sleep,'loadWarnings':r.get('loadWarnings',[]),
         'swapinPages':counter('Swapins',r['memoryAfter'])-counter('Swapins',r['memoryBefore']),
         'swapoutPages':counter('Swapouts',r['memoryAfter'])-counter('Swapouts',r['memoryBefore'])}
 resource=json.loads((source/(r['tag']+'-resources.json')).read_text())
 result['userCpuSeconds']=resource['userCpuSeconds'];result['systemCpuSeconds']=resource['systemCpuSeconds']
 if r['tool']=='gatling':
  errors=[]
  for line in (source/(r['tag']+'.stdout')).read_text().splitlines():
   match=re.match(r'(\d\d):(\d\d):(\d\d)\.(\d{3}) .*\[ERROR\]',line)
   if match:
    hh,mm,ss,ms=map(int,match.groups())
    stamp=datetime.datetime.fromtimestamp(start).replace(hour=hh,minute=mm,second=ss,microsecond=ms*1000).timestamp()
    errors.append({'elapsedSeconds':stamp-start,'message':line[:220]})
  result['frameworkErrors']=errors
  assert all(e['elapsedSeconds']>r['steadyEnd'] for e in errors), 'Gatling framework error before measurement finished'
 results.append(result)
(root/'audit.json').write_text(json.dumps({'totalRequests':sum(r['requests'] for r in runs),'runs':results},indent=2)+'\n')
assert not any(r['sleepEvents'] for r in results), 'sleep overlapped a measured run; see audit.json'
print('Validated',len(runs),'HTTP/2 runs and',sum(r['requests'] for r in runs),'requests.')
