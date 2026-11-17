#!/usr/bin/env python3
"""Profile an existing optimized binary running project/ (2,500 users, 5 s ramp, 40 s);
keeps instrumented evidence separate from timings."""
import argparse, json, os, pathlib, resource, shutil, ssl, subprocess, time, urllib.request
HERE=pathlib.Path(__file__).resolve().parent; ROOT=HERE.parents[1]
a=argparse.ArgumentParser();a.add_argument('--out',type=pathlib.Path,required=True);a.add_argument('--workers',type=int);a.add_argument('--profiler',choices=['xctrace','sample'],default='xctrace');args=a.parse_args()
out=args.out.resolve();out.mkdir(parents=True,exist_ok=False)
resource.setrlimit(resource.RLIMIT_NOFILE,(65536,resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
payload=HERE/'results/2026-11-15-scripted-2500-drained/payload.gz'
plan=out/'project';shutil.copytree(HERE/'project',plan)
ctx=ssl._create_unverified_context()
def stats(path):
 with urllib.request.urlopen('https://127.0.0.1:18443'+path,context=ctx) as r:return json.loads(r.read()) if path.endswith('stats') else r.read()
with (out/'server.log').open('w') as log:
 server=subprocess.Popen([str(ROOT/'target/release/examples/mock_https'),'18443',str(payload)],stdout=log,stderr=log)
 try:
  for i in range(100):
   try:stats('/__stats');break
   except Exception:time.sleep(.1)
  stats('/__reset')
  with (out/'bt.stdout').open('w') as stdout,(out/'bt.stderr').open('w') as stderr:
   command=[str(ROOT/'target/release/bt'),'run',str(plan),'--test','many','--users','2500','--ramp-up','5s','--duration','40s','--insecure','--quiet','--events']
   if args.workers is not None:command += ['--workers',str(args.workers)]
   p=subprocess.Popen(command,stdout=stdout,stderr=stderr)
   time.sleep(12)
   cmd=['xctrace','record','--template','Time Profiler','--attach',str(p.pid),'--time-limit','15s','--output',str(out/'cpu.trace'),'--no-prompt'] if args.profiler=='xctrace' else ['sample',str(p.pid),'15','1','-file',str(out/'sample.txt')]
   with (out/'profiler.log').open('w') as prof:result=subprocess.run(cmd,stdout=prof,stderr=prof,timeout=90)
   code=p.wait(timeout=60)
  evidence={'command':command,'workers':args.workers,'exitCode':code,'profilerExitCode':result.returncode,'server':stats('/__stats')}
  evidence['summary']=next(json.loads(l) for l in reversed((out/'bt.stdout').read_text().splitlines()) if '"type":"summary"' in l)
  (out/'validation.json').write_text(json.dumps(evidence,indent=2))
  assert code==0 and evidence['summary']['errors']==0
  assert evidence['summary']['requests']==sum(evidence['server']['counts'])
  assert evidence['server']['connections']==2501
 finally:server.terminate();server.wait()
