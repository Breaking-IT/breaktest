#!/usr/bin/env python3
"""Profile peer CPU/core placement, separately from uninstrumented measurements."""
import argparse,json,os,pathlib,resource,ssl,subprocess,time,urllib.request
HERE=pathlib.Path(__file__).resolve().parent;ROOT=HERE.parents[1]
p=argparse.ArgumentParser();p.add_argument('tool',choices=['gatling','locust']);p.add_argument('--out',type=pathlib.Path,required=True);a=p.parse_args()
out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
resource.setrlimit(resource.RLIMIT_NOFILE,(65536,resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
records=json.loads((HERE/'results/2026-11-15-final/runs.json').read_text())
cmd=next(r['command'][:] for r in records if r['tool']==a.tool)
if a.tool=='gatling':cmd[cmd.index('-rf')+1]=str(out/'gatling')
env={k:v for k,v in os.environ.items() if not k.startswith(('K6_','BT_','BREAKTEST_','JAVA_OPTS','JDK_JAVA_OPTIONS','GOMAXPROCS'))}
env.update(SECONDS='45',SUMMARY_FILE=str(out/'summary.json'),BASE_URL='https://127.0.0.1:18443')
payload=HERE/'results/2026-11-15-mixed-4000-drained'
server=subprocess.Popen([str(ROOT/'target/release/examples/mock_https'),'18443',*[str(payload/x) for x in ('payload.gz','small.gz','tiny.gz')]],stdout=subprocess.DEVNULL)
ctx=ssl._create_unverified_context()
def control(path):return urllib.request.urlopen('https://127.0.0.1:18443'+path,context=ctx).read()
try:
 time.sleep(.2);control('/__reset')
 with (out/'stdout').open('w') as stdout,(out/'stderr').open('w') as stderr:
  client=subprocess.Popen(cmd,stdout=stdout,stderr=stderr,env=env)
  time.sleep(16)
  with (out/'profiler.log').open('w') as log:
   prof=subprocess.run(['xctrace','record','--template','Time Profiler','--attach',str(client.pid),'--time-limit','15s','--output',str(out/'cpu.trace'),'--no-prompt'],stdout=log,stderr=log,timeout=90)
  code=client.wait(timeout=60)
 stats=json.loads(control('/__stats'))
 if a.tool=='locust':summary=json.loads((out/'summary.json').read_text());requests,errors=summary['requests'],summary['errors']
 else:
  import re
  values=re.findall(r'> Global\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)',(out/'stdout').read_text())[-1]
  requests,errors=int(values[0].replace(',','')),int(values[2].replace(',',''))
 (out/'validation.json').write_text(json.dumps(dict(command=cmd,exitCode=code,profilerExitCode=prof.returncode,requests=requests,errors=errors,server=stats),indent=2))
 assert code==prof.returncode==errors==stats['auditErrors']==0
 assert sum(stats['counts'])==requests and stats['connections']==4001
finally:server.terminate();server.wait()
