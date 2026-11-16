#!/usr/bin/env python3
"""Capture live malloc stacks separately from uninstrumented benchmark timings."""
import argparse, gzip, hashlib, json, os, pathlib, resource, ssl, subprocess, time, urllib.request
HERE=pathlib.Path(__file__).resolve().parent; ROOT=HERE.parents[1]
a=argparse.ArgumentParser();a.add_argument('--out',type=pathlib.Path,required=True);a.add_argument('--workers',type=int);a.add_argument('--binary',type=pathlib.Path,default=ROOT/'target/release/bt');args=a.parse_args()
out=args.out.resolve();out.mkdir(parents=True,exist_ok=False)
(out/'binary-sha256.txt').write_text(hashlib.sha256(args.binary.read_bytes()).hexdigest()+'\n')
resource.setrlimit(resource.RLIMIT_NOFILE,(65536,resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
payload=HERE/'results/2026-11-15-mixed-4000-drained/payload.gz'
body=gzip.decompress(payload.read_bytes())
assets=[]
for i,kib in enumerate([4,8,16,24,32,48,64,80,96,128]):
 data=(body*2)[:kib*1024];compressed=i%2==0
 path=out/f'asset-{i+1:02d}.bin';path.write_bytes(gzip.compress(data,mtime=0) if compressed else data)
 assets.append((str(path),compressed))
manifest=out/'assets.json';manifest.write_text(json.dumps(assets))
plan=out/'plan.yaml';plan.write_text((HERE/'plan.yaml').read_text().replace('USERS','4000').replace('RAMP','26s').replace('HARDSTOP','123s').replace('DEADLINE',str(int(time.time()*1000)+115000)))
ctx=ssl._create_unverified_context()
def stats(path):
 with urllib.request.urlopen('https://127.0.0.1:18443'+path,context=ctx) as r:return json.loads(r.read()) if path.endswith('stats') else r.read()
with (out/'server.log').open('w') as log:
 server=subprocess.Popen([str(ROOT/'target/release/examples/mock_https'),'18443',str(payload),str(payload.parent/'small.gz'),str(payload.parent/'tiny.gz'),'-',str(manifest)],stdout=log,stderr=log)
 try:
  for i in range(100):
   try:stats('/__stats');break
   except Exception:time.sleep(.1)
  stats('/__reset')
  with (out/'bt.stdout').open('w') as stdout,(out/'bt.stderr').open('w') as stderr:
   command=[str(args.binary.resolve()),'run',str(plan),'--test','many','--insecure','--quiet','--events']
   if args.workers is not None:command += ['--workers',str(args.workers)]
   p=subprocess.Popen(command,stdout=stdout,stderr=stderr,env=os.environ | {'MallocStackLogging':'1'})
   time.sleep(65)
   captures={}
   for name,cmd in [('heap',['heap','--showSizes','--sortBySize','--noContent',str(p.pid)]),('allocations',['malloc_history',str(p.pid),'-allBySize']),('vmmap',['vmmap','-summary',str(p.pid)])]:
    with (out/(name+'.txt')).open('w') as log:
     result=subprocess.run(cmd,stdout=log,stderr=log,timeout=45)
     captures[name]=result.returncode
   code=p.wait(timeout=60)
  evidence={'command':command,'workers':args.workers,'rampSeconds':26,'durationSeconds':115,'snapshotStartSeconds':65,'exitCode':code,'captures':captures,'server':stats('/__stats')}
  evidence['summary']=next(json.loads(l) for l in reversed((out/'bt.stdout').read_text().splitlines()) if '"type":"summary"' in l)
  (out/'validation.json').write_text(json.dumps(evidence,indent=2))
  assert code==0 and evidence['summary']['errors']==0
  assert evidence['summary']['requests']==sum(evidence['server']['counts'])
  assert evidence['server']['auditErrors']==0 and evidence['server']['auditedUsers']==4000
  assert all(evidence['server']['counts'][:26])
  assert evidence['server']['connections']==40001
  assert all(code==0 for code in captures.values())
 finally:
  if 'p' in locals() and p.poll() is None:
   p.terminate();p.wait(timeout=15)
  server.terminate();server.wait()
