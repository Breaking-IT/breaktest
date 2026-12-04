#!/usr/bin/env python3
"""Cheap HTTP TypeScript cases (native checks, after() hook, body read, unpaced saturation),
startup, and an optional 30-minute retention soak. Measures --binary alone, or compares it with
--baseline (built from --baseline-revision) in alternating pairs."""
import argparse, hashlib, json, os, pathlib, platform, resource, statistics, subprocess, time, urllib.request
from run import Counters, cpu, sha, capture_source, add_baseline_arguments, comparison_setup, clock_discontinuity
HERE=pathlib.Path(__file__).resolve().parent;ROOT=HERE.parents[1]
def cheap_source(case,base,users,ramp,loops,pacing,hard_stop,version="1.1",changing_url=False):
    """The breaktest.config.ts of one cheap case: one GET of /data per iteration."""
    hook=",after(r,s){if(r.status!==200)s.fail('status');}" if case=='hook' else ''
    if case in ['body','soak']:hook=",response:'keep',after(r,s){if(r.text().length!==256)s.fail('body length');}"
    # Continuously novel URLs challenge request-shape caches during the soak.
    target="`/data/${vu.id}/${vu.iteration}`" if case=='soak' or changing_url else "'/data'"
    load=f',loops:{loops}'+(f",pacing:'{pacing}ms'" if pacing else '')
    return f"import {{flow,defineProject}} from 'breaktest';export const main=flow({{name:'Main'}},async vu=>{{await vu.get({target},{{name:'GET',check:{{status:200}}{hook}}});}});export default defineProject({{profiles:{{local:{{http:{{baseUrl:'{base}',version:'{version}'}},cookies:false}}}},tests:{{many:{{duration:'{hard_stop}s',profile:'local',flows:[{{flow:main,stages:[{{users:{users},ramp:'{ramp}'}}],newUserEachIteration:false{load}}}]}}}}}});"

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--binary',type=pathlib.Path,default=ROOT/'target/release/bt');p.add_argument('--server',type=pathlib.Path,default=ROOT/'target/release/examples/bench_target')
    p.add_argument('--seconds',type=int,default=30);p.add_argument('--pairs',type=int,default=5);p.add_argument('--users',type=int,default=1000);p.add_argument('--workers',type=int,default=2);p.add_argument('--startup-runs',type=int,default=20);p.add_argument('--soak-seconds',type=int,default=0);p.add_argument('--cooldown',type=float,default=5)
    p.add_argument('--soak-kind',choices=['both','baseline','current'],default='both');p.add_argument('--cases',nargs='*',choices=['native','hook','body','saturation'],default=['native','hook','body','saturation']);p.add_argument('--saturation-users',type=int,default=64);p.add_argument('--saturation-requests',type=int,default=500000)
    p.add_argument('--protocol',choices=['http1','https1','http3'],default='http1')
    p.add_argument('--changing-url',action='store_true',help='use a different path for every user and iteration')
    add_baseline_arguments(p)
    a=p.parse_args();variants,labels,comparison_metadata=comparison_setup(p,a)
    if a.soak_kind!='both' and a.soak_kind not in labels:p.error('--soak-kind must name a comparison label: '+', '.join(labels))
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False);binary=a.binary.resolve();server_bin=a.server.resolve();base='http://127.0.0.1:18080'
    target_base=base if a.protocol=='http1' else 'https://127.0.0.1:18444'
    version='3' if a.protocol=='http3' else '1.1'
    soft,hard=resource.getrlimit(resource.RLIMIT_NOFILE);resource.setrlimit(resource.RLIMIT_NOFILE,(min(65536,hard),hard))
    def stats():
        with urllib.request.urlopen(base+'/__stats',timeout=3) as r:return json.load(r)
    try:stats()
    except Exception:pass
    else:raise RuntimeError('port 18080 already has a fixture')
    metadata={'platform':platform.platform(),'machine':platform.machine(),'args':vars(a),'binarySha256':variants[labels[-1]]['sha256'],'serverSha256':hashlib.sha256(server_bin.read_bytes()).hexdigest(),'gitHead':subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip(),'protocol':a.protocol,'methods':'wait4 process CPU/peak RSS, ps 0.5s; exact server-count deltas; paired comparison', 'harnessSha256':sha(pathlib.Path(__file__)), 'lockSha256':sha(ROOT/'Cargo.lock'), 'backgroundProcesses':subprocess.check_output(['ps','-axo','pid,pcpu,comm'],text=True)}
    metadata.update(comparison_metadata)
    metadata['gitStatus']=subprocess.check_output(['git','status','--short'],cwd=ROOT,text=True)
    metadata['harnessHashes']={name:sha(HERE/name) for name in ['cheap.py','run.py']}
    metadata['planIdentity']='identical rendered TypeScript per case/pair'
    (out/'metadata.json').write_text(json.dumps(metadata,default=str,indent=2));capture_source(out);records=[];inputs={}
    log=open(out/'server.log','w');server=subprocess.Popen([str(server_bin),'--http','18080','--https','18444','--body','256','--threads','4'],stdout=log,stderr=subprocess.STDOUT)
    def measure(kind,case,index,seconds,users,pacing,warmup=False,loops=None):
        if loops is None: loops=max(1, __import__('math').ceil((a.saturation_requests//4 if warmup else a.saturation_requests)/users)) if case=='saturation' else seconds*10
        hard_stop=max(seconds+15,180) if case=='saturation' else (__import__('math').ceil(seconds*1.1)+15 if case=='soak' else seconds+15)
        ramp='2s' if pacing and users>1 else '0s'
        tag=f'{case}-{index}-{kind}';run_dir=out/tag;run_dir.mkdir();before=stats()
        source=cheap_source(case,target_base,users,ramp,loops,pacing,hard_stop,version,a.changing_url)
        path=run_dir/'breaktest.config.ts'
        if inputs.setdefault((case,index,warmup),source)!=source:raise RuntimeError('TypeScript inputs differ within a pair')
        path.write_text(source);cmd=[str(variants[kind]['path']),'--format','json','run',str(path),'--test','many','--workers',str(a.workers),'--quiet']+(['--insecure'] if a.protocol!='http1' else []);(run_dir/'command.json').write_text(json.dumps(cmd))
        with open(run_dir/'stdout.jsonl','w') as stdout,open(run_dir/'stderr.txt','w') as stderr:
            child=subprocess.Popen(cmd,stdout=stdout,stderr=stderr);counters=Counters();start=time.monotonic();wall_start=time.time();samples=[]
            while True:
                pid,status,usage=counters.wait4(child.pid)
                if pid:child.returncode=os.waitstatus_to_exitcode(status);break
                try:
                    values=subprocess.check_output(['ps','-o','rss=,time=','-p',str(child.pid)],text=True).split()
                    if len(values)==2:samples.append({'seconds':time.monotonic()-start,'rssMiB':int(values[0])/1024,'cpuSeconds':cpu(values[1])})
                except subprocess.CalledProcessError:pass
                if clock_discontinuity(wall_start,start):
                    child.kill();os.wait4(child.pid,0);raise RuntimeError('host sleep/clock discontinuity invalidated the run')
                if time.monotonic()-start>hard_stop+10:child.kill();os.wait4(child.pid,0);raise RuntimeError('run timed out')
                time.sleep(.01 if case=='startup' else .5)
            elapsed=time.monotonic()-start
        if clock_discontinuity(wall_start,start):raise RuntimeError('host sleep/clock discontinuity invalidated the run')
        (run_dir/'usage.json').write_text(json.dumps({'userSeconds':usage.ru_utime,'systemSeconds':usage.ru_stime,'maxRssRaw':usage.ru_maxrss,'maxRssUnit':'bytes' if platform.system()=='Darwin' else 'KiB','elapsedSeconds':elapsed,'wallSeconds':time.time()-wall_start,'exitCode':child.returncode}|{'instructions':counters.instructions,'cycles':counters.cycles},indent=2))
        (run_dir/'resources.json').write_text(json.dumps(samples))
        if child.returncode:raise RuntimeError((run_dir/'stderr.txt').read_text())
        summaries=[v for line in (run_dir/'stdout.jsonl').read_text().splitlines() if line.startswith('{') and (v:=json.loads(line)).get('type')=='summary'];assert summaries
        summary=summaries[-1];after=stats();answered=after['requests']-before['requests']
        (run_dir/'audit.json').write_text(json.dumps({'before':before,'after':after,'expectedRequests':users*loops,'observedRequests':answered,'summaryRequests':summary['requests']},indent=2))
        assert summary['requests']==answered==users*loops and summary['errors']==0 and summary.get('scriptErrors',0)==0,(summary,answered,users*loops)
        row={'case':case,'kind':kind,'binarySha256':variants[kind]['sha256'],'revision':variants[kind]['revision'],'planSha256':sha(path),'index':index,'warmup':warmup,'requests':answered,'cpuUsPerRequest':(usage.ru_utime+usage.ru_stime)*1e6/answered,**counters.record(answered),'cpuSeconds':usage.ru_utime+usage.ru_stime,'peakRssMiB':usage.ru_maxrss/(1024*1024 if platform.system()=='Darwin' else 1024),'averageRssMiB':statistics.mean([s['rssMiB'] for s in samples if s['seconds']>=min(5,seconds/2)] or [s['rssMiB'] for s in samples] or [usage.ru_maxrss/(1024*1024 if platform.system()=='Darwin' else 1024)]),'seconds':elapsed,'wallSeconds':time.time()-wall_start,'startupMs':summary.get('startupMs'),'summary':summary}
        row['requestsPerSecond']=answered/summary['seconds']
        row['requestP99Ms']=max((v['p99Ms'] for v in summary['rows'] if v['kind']=='request'),default=0)
        if case=='soak':
            early=[v['rssMiB'] for v in samples if 60<=v['seconds']<660];late=[v['rssMiB'] for v in samples if v['seconds']>=samples[-1]['seconds']-600]
            if early and late:
                row['soakEarlyMedianRssMiB']=statistics.median(early)
                row['soakLateMedianRssMiB']=statistics.median(late)
                row['soakGrowthMiB']=statistics.median(late)-statistics.median(early)
                row['soakBudgetMiB']=max(statistics.median(early)*.05,16)
                row['soakGrowthPass']=row['soakGrowthMiB']<=row['soakBudgetMiB']
        records.append(row);(out/'runs.json').write_text(json.dumps(records,indent=2));print(json.dumps({k:row[k] for k in ['case','kind','index','requests','cpuUsPerRequest','instructionsPerRequest','cyclesPerRequest','peakRssMiB']}),flush=True)
    try:
        for _ in range(100):
            try:stats();break
            except Exception:time.sleep(.1)
        for case in a.cases:
            users=a.saturation_users if case=='saturation' else a.users;pacing=0 if case=='saturation' else 100
            for kind in labels:measure(kind,case,0,min(10,a.seconds),users,pacing,True);time.sleep(a.cooldown)
            for i in range(1,a.pairs+1):
                for kind in (labels if i%2 else labels[::-1]):measure(kind,case,i,a.seconds,users,pacing);time.sleep(a.cooldown)
        for i in range(a.startup_runs):
            for kind in (labels if i%2 else labels[::-1]):measure(kind,'startup',i,5,1,0,loops=1)
        if a.soak_seconds:
            for kind in (labels if a.soak_kind=='both' else [a.soak_kind]):measure(kind,'soak',1,a.soak_seconds,a.users,100)
        comparison={}
        for case in ['native','hook','body','saturation','startup','soak']:
            chosen=[r for r in records if r['case']==case and not r['warmup']]
            if not chosen:continue
            metrics=['cpuUsPerRequest','instructionsPerRequest','cyclesPerRequest','peakRssMiB','averageRssMiB','requests','startupMs','requestP99Ms','requestsPerSecond']
            kinds=[kind for kind in labels if any(r['kind']==kind for r in chosen)]
            medians={kind:{field:statistics.median(values) if (values:=[r[field] for r in chosen if r['kind']==kind and r[field] is not None]) else None for field in metrics} for kind in kinds}
            comparison[case]={'comparisonMode':comparison_metadata['comparisonMode'],'relativePercentDefinition':comparison_metadata['relativePercentDefinition'],'medians':medians,'relativePercent':{f:100*(medians[labels[1]][f]/medians[labels[0]][f]-1) if medians[labels[0]][f] and medians[labels[1]][f] is not None else None for f in metrics} if len(kinds)==2 else {}}
        if 'startup' in comparison:
            comparison['startup']['p95Ms']={kind:values[max(0,__import__('math').ceil(len(values)*.95)-1)] if (values:=sorted(r['startupMs'] for r in records if r['case']=='startup' and r['kind']==kind and r['startupMs'] is not None)) else None for kind in labels}
        (out/'comparison.json').write_text(json.dumps(comparison,indent=2));print(json.dumps(comparison,indent=2))
    finally:
        server.terminate()
        try:server.wait(timeout=5)
        except subprocess.TimeoutExpired:server.kill();server.wait()
        log.close()
if __name__=='__main__':main()
