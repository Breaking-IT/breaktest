#!/usr/bin/env python3
"""Profile an existing optimized binary; keeps instrumented evidence separate from timings."""
import argparse, gzip, json, os, pathlib, resource, ssl, subprocess, time, urllib.request
HERE=pathlib.Path(__file__).resolve().parent; ROOT=HERE.parents[1]
a=argparse.ArgumentParser();a.add_argument('--out',type=pathlib.Path,required=True);a.add_argument('--workers',type=int);a.add_argument('--profiler',choices=['xctrace','sample'],default='xctrace');args=a.parse_args()
out=args.out.resolve();out.mkdir(parents=True,exist_ok=False)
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
   command=[str(ROOT/'target/release/bt'),'run',str(plan),'--test','many','--insecure','--quiet','--events']
   if args.workers is not None:command += ['--workers',str(args.workers)]
   p=subprocess.Popen(command,stdout=stdout,stderr=stderr)
   time.sleep(55)
   cmd=['xctrace','record','--template','Time Profiler','--attach',str(p.pid),'--time-limit','52s','--output',str(out/'cpu.trace'),'--no-prompt'] if args.profiler=='xctrace' else ['sample',str(p.pid),'52','1','-file',str(out/'sample.txt')]
   with (out/'profiler.log').open('w') as prof:result=subprocess.run(cmd,stdout=prof,stderr=prof,timeout=90)
   code=p.wait(timeout=60)
  evidence={'command':command,'workers':args.workers,'rampSeconds':26,'durationSeconds':115,'profileWindowSeconds':[55,107],'exitCode':code,'profilerExitCode':result.returncode,'server':stats('/__stats')}
  evidence['summary']=next(json.loads(l) for l in reversed((out/'bt.stdout').read_text().splitlines()) if '"type":"summary"' in l)
  (out/'validation.json').write_text(json.dumps(evidence,indent=2))
  assert code==0 and evidence['summary']['errors']==0
  assert evidence['summary']['requests']==sum(evidence['server']['counts'])
  assert evidence['server']['auditErrors']==0 and evidence['server']['auditedUsers']==4000
  assert all(evidence['server']['counts'][:26])
  assert 4001<=evidence['server']['connections']<=96001
 finally:server.terminate();server.wait()
