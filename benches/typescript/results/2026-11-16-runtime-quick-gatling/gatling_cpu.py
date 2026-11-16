#!/usr/bin/env python3
"""Fresh fixed-work TS/Gatling CPU comparison; builds must finish before invocation."""
import argparse, gzip, hashlib, json, os, pathlib, platform, random, re, resource, shutil
import ssl, statistics, subprocess, time, urllib.request
from run import cpu, sha, clock_discontinuity
HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
JVM = ['-Xmx1G', '-XX:+UseG1GC', '-XX:+ParallelRefProcEnabled', '-XX:MaxInlineLevel=20', '-XX:MaxTrivialSize=12',
       '--add-opens=java.base/java.nio=ALL-UNNAMED', '--add-opens=java.base/jdk.internal.misc=ALL-UNNAMED',
       '--add-opens=java.base/java.lang=ALL-UNNAMED', '--sun-misc-unsafe-memory-access=allow', '--enable-native-access=ALL-UNNAMED',
       '-Dgatling.data.enableAnalytics=false']

def write(path, value):
    path.write_text(json.dumps(value, indent=2, default=str))

def interpolate(samples, key, target):
    for left, right in zip(samples, samples[1:]):
        if left['seconds'] <= target <= right['seconds']:
            ratio = (target-left['seconds'])/(right['seconds']-left['seconds'])
            return left[key] + ratio*(right[key]-left[key])
    raise RuntimeError(f'missing coverage for steady window {target}')

def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ['out','binary','mixed-server','cheap-server','classpath','classes']:
        p.add_argument('--'+name, type=pathlib.Path, required=True)
    p.add_argument('--cases', nargs='+', choices=['mixed','cheap'], default=['mixed','cheap'])
    p.add_argument('--pairs',type=int,default=5)
    p.add_argument('--pilot',action='store_true')
    p.add_argument('--quick',action='store_true',help='diagnostic cheap-only 20-second runs; not an acceptance gate')
    p.add_argument('--cooldown',type=float,default=10)
    a=p.parse_args()
    if a.quick and (a.pilot or a.cases!=['cheap']):p.error('--quick requires --cases cheap without --pilot')
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    soft,hard=resource.getrlimit(resource.RLIMIT_NOFILE);resource.setrlimit(resource.RLIMIT_NOFILE,(min(65536,hard),hard))
    paths=[a.binary,a.mixed_server,a.cheap_server,pathlib.Path(__file__),HERE/'run.py',HERE/'mixed.ts',*sorted((HERE/'gatling').glob('*.java')),*sorted(a.classes.glob('*.class')),a.classes/'gatling.conf',a.classes/'logback.xml']
    jars=[pathlib.Path(v) for v in a.classpath.read_text().strip().split(':')]
    metadata={'args':vars(a),'platform':platform.platform(),'hardware':subprocess.check_output(['sysctl','-n','machdep.cpu.brand_string','hw.ncpu','hw.memsize'],text=True),
              'gitHead':subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip(),
              'gitStatus':subprocess.check_output(['git','status','--short'],cwd=ROOT,text=True),
              'java':subprocess.run(['java','-version'],capture_output=True,text=True).stderr,'jvm':JVM,
              'hashes':{str(v.resolve()):sha(v) for v in paths},'jars':{str(v):sha(v) for v in jars},
              'method':f'{a.pairs} alternating pairs after warmup; exact completed work; wait4 whole-process CPU and ps steady CPU; aggregate console reporting',
              'cpuGate':'TS/Gatling <= 0.80 for full-run and steady medians; all paired ratios reported; noisy evidence inconclusive',
              'backgroundProcesses':subprocess.check_output(['ps','-axo','pid,pcpu,comm'],text=True)}
    write(out/'metadata.json',metadata)
    for v in [pathlib.Path(__file__),HERE/'run.py',HERE/'mixed.ts',*sorted((HERE/'gatling').glob('*.java'))]:shutil.copy2(v,out/v.name)
    shutil.copy2(a.classpath,out/'gatling-classpath.txt')
    shutil.copy2(a.classes/'gatling.conf',out/'gatling.conf')
    shutil.copy2(a.classes/'logback.xml',out/'logback.xml')
    build=a.binary.parent/'candidate-build.json'
    if build.exists():
        proof=json.loads(build.read_text());assert proof['sha256']==sha(a.binary);write(out/'candidate-build.json',proof)
    rng=random.Random(20261115);body=b'token=benchmark-token-0123456789\n'
    while len(body)<65536:body+=('record type=benchmark value='+''.join(rng.choices('abcdef0123456789',k=64))+'\n').encode()
    body=body[:65536-len(b'\nEND-OF-PAYLOAD')]+b'\nEND-OF-PAYLOAD'
    for name,size in [('payload',65536),('small',4096),('tiny',1024)]:(out/(name+'.gz')).write_bytes(gzip.compress(body[:size],mtime=0))
    assets=[]
    for i,kib in enumerate([4,8,16,24,32,48,64,80,96,128]):
        data=(body*2)[:kib*1024];compressed=i%2==0;path=out/f'asset-{i}.bin'
        path.write_bytes(gzip.compress(data,mtime=0) if compressed else data);assets.append([str(path),compressed])
    write(out/'assets.json',assets)
    env={k:v for k,v in os.environ.items() if not k.startswith(('BT_','BREAKTEST_','JAVA_TOOL_OPTIONS','JDK_JAVA_OPTIONS','_JAVA_OPTIONS','JAVA_OPTS'))}
    ctx=ssl._create_unverified_context();records=[]
    def measure(case,kind,index,warmup):
        mixed=case=='mixed';users=8 if a.pilot else (4000 if mixed else 1000)
        loops=(1 if mixed else 30) if a.pilot else ((2 if warmup else 4) if mixed else ((50 if warmup else 200) if a.quick else (100 if warmup else 300)))
        ramp=0 if a.pilot else (26 if mixed else 2);workers=4 if mixed else 2
        expected=users*loops*(26 if mixed else 1);hard=ramp+loops*(26 if mixed else .1)+60
        base='https://127.0.0.1:18443' if mixed else 'http://127.0.0.1:18080'
        def stats():
            with urllib.request.urlopen(base+'/__stats',context=ctx,timeout=5) as r:return json.load(r)
        try:stats()
        except Exception:pass
        else:raise RuntimeError('refusing occupied fixture endpoint '+base)
        d=out/f'{case}-{index}-{kind}';d.mkdir();log=open(d/'server.log','w');proc=None
        server_cmd=[str(a.mixed_server.resolve()),'18443',str(out/'payload.gz'),str(out/'small.gz'),str(out/'tiny.gz'),'-',str(out/'assets.json')] if mixed else [str(a.cheap_server.resolve()),'--http','18080','--https','18444','--body','256','--threads','4']
        server=subprocess.Popen(server_cmd,stdout=log,stderr=subprocess.STDOUT,env=env|{'BENCH_HTTP_VERSION':'2'})
        try:
            for _ in range(100):
                if server.poll() is not None:raise RuntimeError('fixture exited')
                try:stats();break
                except Exception:time.sleep(.1)
            else:raise RuntimeError('fixture unavailable')
            if kind=='gatling':
                cmd=['java',*JVM,f'-Dusers={users}',f'-Dloops={loops}',f'-Dramp={ramp}','-cp',str(a.classes.resolve())+':'+a.classpath.read_text().strip(),'io.gatling.app.Gatling','-s','MixedCpu' if mixed else 'CheapCpu','-rf',str(d/'gatling'),'-nr']
            else:
                if mixed:
                    source=(HERE/'mixed.ts').read_text().replace('const deadline = DEADLINE;','').replace('        if (Date.now() >= deadline) vu.stop("user");\n','')
                    source=source.replace('pacing:"26s"',f'loops:{loops},pacing:"26s"').replace('HARDSTOP',f'{int(hard)}s').replace('USERS',str(users)).replace('RAMP',f'{ramp}s')
                else:
                    source=f"import {{flow,defineProject}} from 'breaktest';export const main=flow({{name:'Main'}},async vu=>{{await vu.get('/data',{{name:'GET',check:{{status:200}}}});}});export default defineProject({{profiles:{{local:{{http:{{baseUrl:'{base}',version:'1.1'}},cookies:false}}}},tests:{{many:{{duration:'{int(hard)}s',profile:'local',flows:[{{flow:main,stages:[{{users:{users},ramp:'{ramp}s'}}],loops:{loops},pacing:'100ms'}}]}}}}}});"
                plan=d/'breaktest.config.ts';plan.write_text(source)
                cmd=[str(a.binary.resolve()),'--format','json','run',str(plan),'--test','many','--workers',str(workers),'--insecure','--quiet']
            write(d/'command.json',cmd)
            with open(d/'stdout.txt','w') as stdout,open(d/'stderr.txt','w') as stderr:
                start=time.monotonic();wall=time.time();proc=subprocess.Popen(cmd,stdout=stdout,stderr=stderr,env=env)
                samples=[]
                while True:
                    pid,status,usage=os.wait4(proc.pid,os.WNOHANG)
                    if pid:proc.returncode=os.waitstatus_to_exitcode(status);break
                    rows=subprocess.run(['ps','-o','rss=,time=','-p',str(proc.pid)],capture_output=True,text=True).stdout.split()
                    audit=stats();count=sum(audit['counts']) if mixed else audit['requests']
                    if len(rows)==2 and int(rows[0])>0:samples.append({'seconds':time.monotonic()-start,'cpuSeconds':cpu(rows[1]),'rssMiB':int(rows[0])/1024,'requests':count})
                    if clock_discontinuity(wall,start):raise RuntimeError('sleep/clock discontinuity')
                    if time.monotonic()-start>hard+30:raise RuntimeError('client deadline exceeded')
                    time.sleep(.5)
            elapsed=time.monotonic()-start
            write(d/'resources.json',samples);write(d/'usage.json',{'userSeconds':usage.ru_utime,'systemSeconds':usage.ru_stime,'maxRssRaw':usage.ru_maxrss,'maxRssUnit':'bytes' if platform.system()=='Darwin' else 'KiB','elapsedSeconds':elapsed,'wallSeconds':time.time()-wall,'exitCode':proc.returncode})
            if proc.returncode or clock_discontinuity(wall,start):raise RuntimeError(f'{d.name}: client failed')
            stdout=(d/'stdout.txt').read_text();stderr=(d/'stderr.txt').read_text()
            if kind=='gatling':
                totals=re.findall(r'> Global\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)\s+\|\s+([\d,]+)',stdout)
                if not totals:raise RuntimeError('Gatling global result missing')
                count,ok,errors=map(lambda v:int(v.replace(',','')),totals[-1])
                if re.search(r'\bERROR\b|Exception',stdout+'\n'+stderr):raise RuntimeError('Gatling runtime/cleanup error')
                if list(d.rglob('simulation.log')):raise RuntimeError('per-request writer unexpectedly enabled')
                assert ok==count and errors==0
            else:
                summary=next(v for line in reversed(stdout.splitlines()) if line.startswith('{') and (v:=json.loads(line)).get('type')=='summary')
                count=summary['requests'];errors=summary['errors'];assert not errors and not summary.get('scriptErrors',0)
            audit=stats();write(d/'audit.json',audit)
            assert count==expected,(count,expected)
            if mixed:
                assert sum(audit['counts'])==count and audit['h2Requests']==count and audit['h1Requests']==0 and audit['auditErrors']==0 and audit['auditedUsers']==users,audit
                assert audit['counts'][:26]==[users*loops]*26 and not any(audit['counts'][26:])
            else:assert audit['requests']==count,audit
            first=next(s['seconds'] for s in samples if s['requests']>0)
            # Two complete mixed pacing cycles at all users, or 20 s cheap plateau.
            begin=first+(30 if mixed else 5);end=begin+(52 if mixed else (10 if a.quick else 20))
            steady=None;rate=None
            if not warmup and not a.pilot:
                requests=interpolate(samples,'requests',end)-interpolate(samples,'requests',begin)
                steady=(interpolate(samples,'cpuSeconds',end)-interpolate(samples,'cpuSeconds',begin))*1e6/requests
                rate=requests/(end-begin)
                target=users if mixed else users*10
                assert .95*target<=rate<=1.05*target,(rate,target)
            row={'case':case,'kind':kind,'index':index,'warmup':warmup,'requests':count,'errors':errors,'seconds':elapsed,
                 'cpuUsPerRequest':(usage.ru_utime+usage.ru_stime)*1e6/count,'steadyCpuUsPerRequest':steady,'steadyRps':rate,
                 'steadyWindow':[begin,end] if steady is not None else None,
                 'averageRssMiB':statistics.mean(s['rssMiB'] for s in samples if first<=s['seconds']<=samples[-1]['seconds']),
                 'peakRssMiB':usage.ru_maxrss/(1024*1024 if platform.system()=='Darwin' else 1024)}
            records.append(row);write(out/'runs.json',records);print(json.dumps(row),flush=True)
        finally:
            if proc is not None and proc.returncode is None:
                proc.kill();proc.wait()
            server.terminate()
            try:server.wait(timeout=5)
            except subprocess.TimeoutExpired:server.kill();server.wait()
            log.close()
    for case in a.cases:
        for kind in ['typescript','gatling']:measure(case,kind,0,True);time.sleep(a.cooldown)
        for index in range(1,a.pairs+1):
            for kind in (['typescript','gatling'] if index%2 else ['gatling','typescript']):
                measure(case,kind,index,False);time.sleep(a.cooldown)
    result={}
    for case in a.cases:
        rows=[r for r in records if r['case']==case and not r['warmup']]
        fields=['cpuUsPerRequest','steadyCpuUsPerRequest','steadyRps','averageRssMiB','peakRssMiB']
        medians={k:{f:statistics.median(vals) if (vals:=[r[f] for r in rows if r['kind']==k and r[f] is not None]) else None for f in fields} for k in ['typescript','gatling']}
        ratios={f:medians['typescript'][f]/medians['gatling'][f] if medians['gatling'][f] else None for f in fields}
        paired={f:[next(r[f] for r in rows if r['index']==i and r['kind']=='typescript')/next(r[f] for r in rows if r['index']==i and r['kind']=='gatling') for i in range(1,a.pairs+1)] for f in ['cpuUsPerRequest','steadyCpuUsPerRequest'] if ratios[f] is not None}
        result[case]={'medians':medians,'tsOverGatling':ratios,'pairedRatios':paired,'cpuGate':'diagnostic only' if a.quick else 'pilot only' if a.pilot else ('pass' if all(ratios[f]<=.8 and max(paired[f])<=.8 for f in paired) else 'not passed')}
    write(out/'comparison.json',result);print(json.dumps(result,indent=2),flush=True)
if __name__=='__main__':main()
