#!/usr/bin/env python3
"""Controlled local HTTPS CPU comparison of bt and k6; macOS/Linux process CPU from wait4 rusage.
bt runs the TypeScript project in project/ with `--duration` and `--param PACING=...`."""
import argparse,json,os,pathlib,platform,shutil,ssl,statistics,subprocess,time,urllib.request
HERE=pathlib.Path(__file__).resolve().parent;ROOT=HERE.parents[1]

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--seconds',type=int,default=30);parser.add_argument('--repeats',type=int,default=3);parser.add_argument('--out',type=pathlib.Path,required=True);a=parser.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    ctx=ssl._create_unverified_context();base='https://127.0.0.1:18443'
    def control(path):
        with urllib.request.urlopen(base+path,context=ctx,timeout=5) as r:return r.read()
    serverlog=open(out/'server.log','w');server=subprocess.Popen([str(ROOT/'target/release/examples/mock_https'),'18443'],stdout=serverlog,stderr=subprocess.STDOUT)
    records=[]
    env={k:v for k,v in os.environ.items() if not k.startswith(('K6_','BT_','BREAKTEST_'))}
    env.update({'K6_NO_USAGE_REPORT':'true','GOMAXPROCS':'1'})
    metadata={'platform':platform.platform(),'machine':platform.machine(),'k6':subprocess.check_output(['k6','version'],text=True).strip(),'rustc':subprocess.check_output(['rustc','--version'],text=True).strip(),'gitHead':subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip(),'dirtyWorktree':True,'vus':1,'groups':4,'requestsPerGroup':10,'targetRps':1000,'http':'HTTPS HTTP/1.1 keep-alive','payloadBytes':256,'bodyRetention':'discarded by both','cpuBudget':'bt --workers 1; k6 GOMAXPROCS=1 (not CPU affinity)','metricScope':'whole client process user+system CPU; excludes separately hosted mock server; includes startup and shutdown','serverPid':server.pid,'secondsPerRun':a.seconds,'repeats':a.repeats}
    if platform.system()=='Darwin':metadata['hardware']=subprocess.check_output(['sysctl','-n','machdep.cpu.brand_string','hw.ncpu','hw.memsize'],text=True).strip().splitlines()
    (out/'metadata.json').write_text(json.dumps(metadata,indent=2))
    shutil.copytree(HERE/'project',out/'source-project')
    def run(tool,tag,seconds,cycle):
        control('/__reset')
        if tool=='k6':
            cmd=['k6','run','--quiet','--no-usage-report','--config',str(HERE/'config.json'),str(HERE/'k6.js')]
            runenv=env|{'DURATION':f'{seconds}s','CYCLE_MS':str(cycle),'BASE_URL':base,'SUMMARY_FILE':str(out/f'{tag}-summary.json')}
        else:
            cmd=[str(ROOT/'target/release/bt'),'run',str(out/'source-project'),'--no-db','--test','one','--duration',f'{seconds}s','--param',f'PACING={cycle:.4f}ms','--insecure','--workers','1','--quiet','--events'];runenv=env
        with open(out/f'{tag}.stdout','w') as stdout,open(out/f'{tag}.stderr','w') as stderr:
            start=time.monotonic();p=subprocess.Popen(cmd,stdout=stdout,stderr=stderr,env=runenv,cwd=HERE)
            _,status,usage=os.wait4(p.pid,0);elapsed=time.monotonic()-start;p.returncode=os.waitstatus_to_exitcode(status)
        if p.returncode:raise RuntimeError(f'{tag} failed ({p.returncode}); inspect its stderr')
        stats=json.loads(control('/__stats'));counts=stats['counts'];server_requests=sum(counts)
        if tool=='k6':
            summary=json.loads((out/f'{tag}-summary.json').read_text());metrics=summary['metrics'];requests=metrics['http_reqs']['values']['count'];rps=metrics['http_reqs']['values']['rate'];errors=metrics['http_req_failed']['values']['passes'];latency=metrics['http_req_duration']['values'];max_vus=metrics['vus_max']['values']['max']
        else:
            events=[json.loads(line) for line in (out/f'{tag}.stdout').read_text().splitlines()];summary=next(e for e in reversed(events) if e.get('type')=='summary');requests=summary['requests'];rps=requests/summary['seconds'];errors=summary['errors'];latency=None;max_vus=max((e.get('users',0) for e in events if e.get('type')=='tick'),default=1)
        cpu=usage.ru_utime+usage.ru_stime
        record={'tool':tool,'tag':tag,'seconds':seconds,'cycleMs':cycle,'requests':requests,'rps':rps,'errors':errors,'maxVus':max_vus,'wallSeconds':elapsed,'userCpuSeconds':usage.ru_utime,'systemCpuSeconds':usage.ru_stime,'cpuSeconds':cpu,'cpuPercentOneCore':cpu/elapsed*100,'cpuMicrosecondsPerRequest':cpu/requests*1e6,'peakRssMiB':usage.ru_maxrss/(1024**2 if platform.system()=='Darwin' else 1024),'serverRequests':server_requests,'serverCounts':counts,'serverTlsConnectionsIncludingStats':stats['connections'],'latencyMs':latency,'command':cmd}
        if errors or max_vus>1 or min(counts)<=0 or max(counts)-min(counts)>1 or abs(server_requests-requests)>2:raise RuntimeError(f'Invalid workload in {tag}: {record}')
        records.append(record);(out/'runs.json').write_text(json.dumps(records,indent=2));print(json.dumps({k:record[k] for k in ('tool','tag','rps','errors','cpuPercentOneCore','cpuMicrosecondsPerRequest')}),flush=True)
        return rps
    try:
        for _ in range(100):
            if server.poll() is not None:raise RuntimeError('HTTPS mock exited; check server.log')
            try:control('/__stats');break
            except Exception:time.sleep(.1)
        else:raise RuntimeError('HTTPS mock did not become ready')
        cycles={'bt':40.0,'k6':40.0}
        for tool in ('bt','k6'):
            for attempt in range(2):
                rate=run(tool,f'pilot-{tool}-{attempt+1}',5,cycles[tool]);cycles[tool]*=rate/1000
        for repetition in range(a.repeats):
            for tool in (('bt','k6') if repetition%2==0 else ('k6','bt')):
                run(tool,f'measured-{repetition+1}-{tool}',a.seconds,cycles[tool])
        measured=[r for r in records if r['tag'].startswith('measured')]
        aggregates={}
        for tool in ('bt','k6'):
            rows=[r for r in measured if r['tool']==tool];aggregates[tool]={key:statistics.median(r[key] for r in rows) for key in ('rps','cpuPercentOneCore','cpuMicrosecondsPerRequest','cpuSeconds','peakRssMiB')};aggregates[tool]['minRps']=min(r['rps'] for r in rows);aggregates[tool]['maxRps']=max(r['rps'] for r in rows)
        result={'metadata':metadata,'cycles':cycles,'median':aggregates,'cpuReductionPercent':(1-aggregates['bt']['cpuMicrosecondsPerRequest']/aggregates['k6']['cpuMicrosecondsPerRequest'])*100}
        (out/'summary.json').write_text(json.dumps(result,indent=2));print('COMPLETE '+json.dumps(result['median']),flush=True)
    finally:server.terminate();server.wait(timeout=10);serverlog.close()

if __name__=='__main__':main()
