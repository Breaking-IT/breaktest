#!/usr/bin/env python3
"""Negative control: corrupt only the large body's end marker; every engine must reject it.
Run after, never concurrently with, the benchmark (uses the same local fixture port).
"""
import argparse,csv,gzip,json,os,pathlib,re,subprocess,time,urllib.request,ssl
HERE=pathlib.Path(__file__).resolve().parent
ROOT=HERE.parents[1]
p=argparse.ArgumentParser();p.add_argument('results',type=pathlib.Path);a=p.parse_args()
r=a.results.resolve();out=r.parent/'negative-control';out.mkdir(exist_ok=False)
runs=json.loads((r/'runs.json').read_text());commands={x['tool']:x['command'] for x in runs}
body=(r/'payload.txt').read_bytes().replace(b'END-OF-PAYLOAD',b'BAD-OF-PAYLOAD')
(out/'bad.gz').write_bytes(gzip.compress(body,mtime=0))
server=subprocess.Popen([str(ROOT/'target/release/examples/mock_https'),'18443',str(out/'bad.gz'),str(r/'small.gz'),str(r/'tiny.gz')],stdout=subprocess.DEVNULL)
ctx=ssl._create_unverified_context()
def control(path):return urllib.request.urlopen('https://127.0.0.1:18443'+path,context=ctx).read()
results=[]
try:
 time.sleep(.2)
 for tool,cmd in commands.items():
  control('/__reset')
  env={k:v for k,v in os.environ.items() if not k.startswith(('K6_','BT_','BREAKTEST_','JAVA_OPTS','JDK_JAVA_OPTIONS','GOMAXPROCS'))}
  env.update(USERS='1',SECONDS='4',RAMP='0s',BASE_URL='https://127.0.0.1:18443',SUMMARY_FILE=str(out/f'{tool}-summary.json'),K6_NO_USAGE_REPORT='true')
  cmd=cmd[:]
  if tool=='bt':
   plan=(HERE/'plan.yaml').read_text().replace('HARDSTOP','12s').replace('DEADLINE',str(int(time.time()*1000)+4000)).replace('USERS','1').replace('RAMP','0s')
   file=out/'bt.yaml';file.write_text(plan);cmd[2]=str(file)
  elif tool=='gatling':
   cmd=[{'-Dusers=4000':'-Dusers=1','-Dseconds=45':'-Dseconds=4','-Dramp=5':'-Dramp=0'}.get(x,x) for x in cmd]
   cmd[cmd.index('-rf')+1]=str(out/'gatling')
  elif tool=='locust':
   for flag,value in [('--users','1'),('--spawn-rate','100'),('--run-time','4')]:cmd[cmd.index(flag)+1]=value
  elif tool=='jmeter':
   cmd=[{'-Jbench.threads=4000':'-Jbench.threads=1','-Jbench.seconds=45':'-Jbench.seconds=4','-Jbench.ramp=5':'-Jbench.ramp=0'}.get(x,x) for x in cmd]
   cmd[cmd.index('-j')+1]=str(out/'jmeter.log');cmd[cmd.index('-l')+1]=str(out/'jmeter.jtl')
  result=subprocess.run(cmd,env=env,capture_output=True,text=True,timeout=30,cwd=out)
  (out/f'{tool}.stdout').write_text(result.stdout);(out/f'{tool}.stderr').write_text(result.stderr)
  if tool=='bt':
   events=[json.loads(x) for x in result.stdout.splitlines() if x.startswith('{')];summary=next(x for x in reversed(events) if x.get('type')=='summary');errors=summary['errors']
  elif tool=='k6':errors=json.loads((out/f'{tool}-summary.json').read_text())['metrics']['checks']['values']['fails']
  elif tool=='locust':errors=json.loads((out/f'{tool}-summary.json').read_text())['errors']
  elif tool=='gatling':
   matches=re.findall(r'> Global\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)',result.stdout);errors=int(matches[-1][2].replace(',',''))
  else:errors=sum(x['success']!='true' for x in csv.DictReader((out/'jmeter.jtl').open()) if x['label'].endswith('-large'))
  stats=json.loads(control('/__stats'));record={'tool':tool,'exitCode':result.returncode,'failedChecksOrRequests':errors,'scriptAuditErrors':stats['auditErrors'],'routeCounts':stats['counts'][:6]}
  results.append(record);(out/'results.json').write_text(json.dumps(results,indent=2));print(json.dumps(record),flush=True)
  assert errors>0 and stats['auditErrors']==0, record
finally:server.terminate();server.wait()
