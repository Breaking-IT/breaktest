#!/usr/bin/env python3
"""Mixed HTTPS TypeScript benchmark against the audited local fixture (mixed.ts).
Without --baseline it measures --binary alone: one warmup run, then --pairs measured runs.
With --baseline and --baseline-revision it compares two binaries on the same TypeScript
project: one warmup pair, then >=5 alternating measured pairs. Run only after builds finish.
"""
import argparse, ctypes, gzip, hashlib, json, os, pathlib, platform, random, resource, ssl
import statistics, subprocess, time, urllib.request, tarfile
HERE=pathlib.Path(__file__).resolve().parent
ROOT=HERE.parents[1]

def sha(path): return hashlib.sha256(path.read_bytes()).hexdigest()
def capture_source(out):
    # Include new untracked implementation files: a git diff alone cannot reproduce them.
    with tarfile.open(out/'source.tar.gz','w:gz') as archive:
        for base in ['Cargo.toml','Cargo.lock','rust-toolchain.toml','.cargo','crates','packages','apps/studio','benches/script-engines','benches/typescript','examples','docs','schemas']:
            path=ROOT/base
            candidates=[path] if path.is_file() else sorted(path.rglob('*'))
            for file in candidates:
                if file.is_file() and not any(part in {'node_modules','target','.git','results','__pycache__'} for part in file.parts):
                    archive.add(file,arcname=str(file.relative_to(ROOT)),recursive=False)
class _RusageV4(ctypes.Structure):
    _fields_=[('ri_uuid',ctypes.c_uint8*16)]+[(n,ctypes.c_uint64) for n in (
        'ri_user_time ri_system_time ri_pkg_idle_wkups ri_interrupt_wkups ri_pageins ri_wired_size ri_resident_size '
        'ri_phys_footprint ri_proc_start_abstime ri_proc_exit_abstime ri_child_user_time ri_child_system_time '
        'ri_child_pkg_idle_wkups ri_child_interrupt_wkups ri_child_pageins ri_child_elapsed_abstime ri_diskio_bytesread '
        'ri_diskio_byteswritten ri_cpu_time_qos_default ri_cpu_time_qos_maintenance ri_cpu_time_qos_background '
        'ri_cpu_time_qos_utility ri_cpu_time_qos_legacy ri_cpu_time_qos_user_initiated ri_cpu_time_qos_user_interactive '
        'ri_billed_system_time ri_serviced_system_time ri_logical_writes ri_lifetime_max_phys_footprint ri_instructions '
        'ri_cycles ri_billed_energy ri_serviced_energy ri_interval_max_phys_footprint ri_runnable_time').split()]
try:
    _libproc=ctypes.CDLL('/usr/lib/libproc.dylib');_libproc.proc_pid_rusage.argtypes=[ctypes.c_int,ctypes.c_int,ctypes.c_void_p]
except OSError:_libproc=None

class Counters:
    """Instructions retired and cycles of one child process (macOS proc_pid_rusage, RUSAGE_INFO_V4).
    The reading is gone once the child is reaped, so wait4() here peeks with waitid(WNOWAIT) first and
    reads the exited-but-unreaped child before reaping it. This replaces the plain
    os.wait4(pid,WNOHANG) of the sampling loop; it adds no subprocess and no timing of its own."""
    def __init__(self):self.instructions=self.cycles=None
    def sample(self,pid):
        if _libproc is None:return
        r=_RusageV4()
        if _libproc.proc_pid_rusage(pid,4,ctypes.byref(r))==0:self.instructions,self.cycles=r.ri_instructions,r.ri_cycles
    def wait4(self,pid):
        """Like os.wait4(pid,os.WNOHANG): (0,0,None) while the child lives, else (pid,status,rusage)."""
        exited=os.waitid(os.P_PID,pid,os.WEXITED|os.WNOHANG|os.WNOWAIT) is not None
        self.sample(pid)
        return os.wait4(pid,0) if exited else (0,0,None)
    def record(self,requests):
        i,c=self.instructions,self.cycles
        return {'instructions':i,'cycles':c,'instructionsPerRequest':i/requests if i is not None else None,'cyclesPerRequest':c/requests if c is not None else None}
def cpu(text):
    days,_,text=text.rpartition('-');value=0.
    for part in text.split(':'):value=value*60+float(part)
    return value+(int(days)*86400 if days else 0)
def add_baseline_arguments(parser):
    parser.add_argument('--binary-revision', help='git revision used to build --binary when the harness lives in another worktree')
    parser.add_argument('--baseline',type=pathlib.Path,help='compare this baseline binary with --binary on the same TypeScript project')
    parser.add_argument('--baseline-revision',help='git commit used to build --baseline; required with that option')

def comparison_setup(parser,args):
    """Labels are ['current'] alone, or ['baseline','current'] with --baseline."""
    if bool(args.baseline)!=bool(args.baseline_revision):
        parser.error('--baseline and --baseline-revision must be supplied together')
    current=subprocess.check_output(['git','rev-parse','--verify',(args.binary_revision or 'HEAD')+'^{commit}'],cwd=ROOT,text=True).strip()
    variants={}
    if args.baseline:
        try:baseline=subprocess.check_output(['git','rev-parse','--verify',args.baseline_revision+'^{commit}'],cwd=ROOT,text=True,stderr=subprocess.PIPE).strip()
        except subprocess.CalledProcessError:parser.error('--baseline-revision must identify a commit available in this repository')
        variants['baseline']={'path':args.baseline.resolve(),'revision':baseline}
    variants['current']={'path':args.binary.resolve(),'revision':current}
    digests={}
    for kind,variant in variants.items():
        if not variant['path'].is_file():parser.error(f'{kind} binary does not exist: {variant["path"]}')
        if variant['path'] not in digests:digests[variant['path']]=sha(variant['path'])
        variant['sha256']=digests[variant['path']]
    labels=list(variants)
    metadata={'comparisonMode':'revision-ab' if args.baseline else 'single-binary','binaries':variants,
              'currentRevision':current,'baselineRevision':variants['baseline']['revision'] if args.baseline else None,
              'relativePercentDefinition':f'100 * ({labels[1]} / {labels[0]} - 1)' if len(labels)==2 else None}
    return variants,labels,metadata

def render(template,users,seconds,ramp):
    """mixed.ts with its placeholders filled in, except DEADLINE (absolute, set per run)."""
    return template.replace('HARDSTOP',f'{seconds+15}s').replace('USERS',str(users)).replace('RAMP',f'{ramp}s')

def clock_discontinuity(wall_start,monotonic_start):
    return abs((time.time()-wall_start)-(time.monotonic()-monotonic_start))>5

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out',type=pathlib.Path,required=True)
    parser.add_argument('--binary',type=pathlib.Path,default=ROOT/'target/release/bt')
    parser.add_argument('--server',type=pathlib.Path,default=ROOT/'target/release/examples/mock_https')
    parser.add_argument('--users',type=int,default=4000)
    parser.add_argument('--seconds',type=int,default=115)
    parser.add_argument('--ramp',type=int,default=26)
    parser.add_argument('--pairs',type=int,default=5)
    parser.add_argument('--workers',type=int,default=4)
    parser.add_argument('--cooldown',type=float,default=15)
    parser.add_argument('--warmup-seconds',type=int,default=35)
    add_baseline_arguments(parser)
    parser.add_argument('--variant', action='append', nargs=3, metavar=('LABEL','REVISION','BINARY'),
                        help='measure named revisions in balanced blocks of four (supply four variants)')
    args=parser.parse_args()
    if args.variant:
        if len(args.variant)!=4 or len({v[0] for v in args.variant})!=4 or args.baseline or args.baseline_revision:
            parser.error('--variant requires four distinct labels and replaces --baseline')
        variants={}
        for label,revision,binary_path in args.variant:
            if not label.isalnum():
                parser.error('variant labels must be alphanumeric')
            revision=subprocess.check_output(['git','rev-parse','--verify',revision+'^{commit}'],cwd=ROOT,text=True).strip()
            path=pathlib.Path(binary_path).resolve()
            variants[label]={'path':path,'revision':revision,'sha256':sha(path)}
        labels=list(variants)
        comparison_metadata={'comparisonMode':'four-revision-blocks','binaries':variants,'relativePercentDefinition':None}
    else:
        variants,labels,comparison_metadata=comparison_setup(parser,args)
    assert args.users>0 and args.pairs>0 and args.seconds>args.ramp>=0
    out=args.out.resolve();out.mkdir(parents=True,exist_ok=False)
    binary=args.binary.resolve();server_binary=args.server.resolve()
    soft,hard=resource.getrlimit(resource.RLIMIT_NOFILE);resource.setrlimit(resource.RLIMIT_NOFILE,(min(65536,hard),hard))
    rng=random.Random(20261115);body=b'token=benchmark-token-0123456789\n'
    while len(body)<65536:body+=('record type=benchmark value='+''.join(rng.choices('abcdef0123456789',k=64))+'\n').encode()
    body=body[:65536-len(b'\nEND-OF-PAYLOAD')]+b'\nEND-OF-PAYLOAD'
    for name,size in [('payload',65536),('small',4096),('tiny',1024)]:
        (out/(name+'.gz')).write_bytes(gzip.compress(body[:size],mtime=0))
    assets=[]
    for i,kib in enumerate([4,8,16,24,32,48,64,80,96,128]):
        data=(body*2)[:kib*1024];compressed=i%2==0
        path=out/f'asset-{i}.bin';path.write_bytes(gzip.compress(data,mtime=0) if compressed else data);assets.append([str(path),compressed])
    (out/'assets.json').write_text(json.dumps(assets))
    ts=(HERE/'mixed.ts').read_text()
    (out/'source-typescript.ts').write_text(ts)
    ctx=ssl._create_unverified_context()
    def control(path):
        with urllib.request.urlopen('https://127.0.0.1:18443'+path,context=ctx,timeout=5) as r:return r.read()
    try:
        control('/__stats')
    except Exception: pass
    else: raise RuntimeError('port 18443 already serves a fixture; refusing to reuse an unknown process')
    source_paths=[p for base in ['crates','packages'] for p in (ROOT/base).rglob('*') if p.is_file() and p.suffix in {'.rs','.js','.ts','.toml'} and 'node_modules' not in p.parts]
    metadata={'platform':platform.platform(),'machine':platform.machine(),'args':vars(args)|{'out':str(out),'binary':str(binary),'server':str(server_binary)},
              'gitHead':subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip(),
              'gitStatus':subprocess.check_output(['git','status','--short'],cwd=ROOT,text=True),
              'rustc':subprocess.check_output(['rustc','-Vv'],text=True),'binarySha256':variants[labels[-1]]['sha256'],'serverSha256':sha(server_binary),
              'sourceHashes':{str(p.relative_to(ROOT)):sha(p) for p in source_paths},'lockSha256':sha(ROOT/'Cargo.lock'),
              'harnessSha256':sha(pathlib.Path(__file__)),'httpVersion':'2','requestsPerIteration':26,'pacingSeconds':26,
              'measurement':'wait4 user+system CPU, maxrss; instructions and cycles from proc_pid_rusage (last reading, taken from the unreaped child); ps every 0.5s; server audit and protocol counters',
              'backgroundProcesses':subprocess.check_output(['ps','-axo','pid,pcpu,comm'],text=True)}
    metadata.update(comparison_metadata)
    metadata['templateSha256']=hashlib.sha256(ts.encode()).hexdigest()
    metadata['planIdentity']='same TypeScript template (mixed.ts) and substitutions; absolute DEADLINE is generated for each run'
    (out/'metadata.json').write_text(json.dumps(metadata,indent=2,default=str))
    capture_source(out)
    (out/'source.diff').write_bytes(subprocess.check_output(['git','diff','--binary'],cwd=ROOT))
    records=[];inputs={}
    def run(kind,index,warmup=False):
        seconds=args.warmup_seconds if warmup else args.seconds
        ramp=min(args.ramp,max(0,seconds-5))
        tag=f'{"warmup" if warmup else "pair"}-{index}-{kind}'
        run_dir=out/tag;run_dir.mkdir()
        log=open(run_dir/'server.log','w')
        server=subprocess.Popen([str(server_binary),'18443',str(out/'payload.gz'),str(out/'small.gz'),str(out/'tiny.gz'),'-',str(out/'assets.json')],stdout=log,stderr=subprocess.STDOUT,env=os.environ|{'BENCH_HTTP_VERSION':'2'})
        try:
            for _ in range(100):
                if server.poll() is not None:raise RuntimeError('fixture exited: '+(run_dir/'server.log').read_text())
                try:control('/__stats');break
                except Exception:time.sleep(.1)
            else:raise RuntimeError('fixture did not start')
            deadline=int((time.time()+seconds)*1000)
            normalized=render(ts,args.users,seconds,ramp)
            normalized_sha=hashlib.sha256(normalized.encode()).hexdigest()
            if inputs.setdefault((warmup,index),normalized_sha)!=normalized_sha:raise RuntimeError('TypeScript inputs differ within a pair')
            source=normalized.replace('DEADLINE',str(deadline))
            plan=run_dir/'breaktest.config.ts';plan.write_text(source)
            cmd=[str(variants[kind]['path']),'--format','json','run',str(plan),'--test','many','--workers',str(args.workers),'--insecure','--quiet']
            (run_dir/'command.json').write_text(json.dumps(cmd))
            with open(run_dir/'stdout.jsonl','w') as stdout,open(run_dir/'stderr.txt','w') as stderr:
                proc=subprocess.Popen(cmd,stdout=stdout,stderr=stderr);counters=Counters()
                samples=[];started=time.monotonic();wall_start=time.time()
                while True:
                    pid,status,usage=counters.wait4(proc.pid)
                    if pid:
                        proc.returncode=os.waitstatus_to_exitcode(status);break
                    try:
                        rows=subprocess.check_output(['ps','-o','rss=,time=','-p',str(proc.pid)],text=True).split()
                        if len(rows)==2:samples.append({'seconds':time.monotonic()-started,'rssMiB':int(rows[0])/1024,'cpuSeconds':cpu(rows[1])})
                    except subprocess.CalledProcessError:pass
                    if clock_discontinuity(wall_start,started):
                        proc.kill();os.wait4(proc.pid,0);raise RuntimeError('host sleep/clock discontinuity invalidated the run')
                    if time.monotonic()-started>seconds+35:
                        proc.kill();os.wait4(proc.pid,0);raise RuntimeError('run exceeded hard deadline')
                    time.sleep(.5)
                elapsed=time.monotonic()-started
            if clock_discontinuity(wall_start,started):raise RuntimeError('host sleep/clock discontinuity invalidated the run')
            (run_dir/'resources.json').write_text(json.dumps(samples))
            (run_dir/'usage.json').write_text(json.dumps({'userSeconds':usage.ru_utime,'systemSeconds':usage.ru_stime,'maxRssRaw':usage.ru_maxrss,'maxRssUnit':'bytes' if platform.system()=='Darwin' else 'KiB','elapsedSeconds':elapsed,'wallSeconds':time.time()-wall_start,'exitCode':proc.returncode}|{'instructions':counters.instructions,'cycles':counters.cycles},indent=2))
            if proc.returncode:raise RuntimeError(f'{tag} failed ({proc.returncode}): '+(run_dir/'stderr.txt').read_text()[-6000:])
            events=[json.loads(line) for line in (run_dir/'stdout.jsonl').read_text().splitlines() if line.startswith('{')]
            summary=next((v for v in reversed(events) if v.get('type')=='summary'),None)
            if not summary:raise RuntimeError('no summary')
            audit=json.loads(control('/__stats'));(run_dir/'audit.json').write_text(json.dumps(audit,indent=2))
            count=sum(audit['counts'])
            if summary['errors'] or summary.get('scriptErrors',0) or audit['auditErrors'] or audit['h1Requests'] or audit['h2Requests']!=count or count!=summary['requests']:
                raise RuntimeError(f'correctness/protocol audit failed: {summary} {audit}')
            if audit['auditedUsers']!=args.users:raise RuntimeError('not every configured user reached audited requests')
            steady=[s['rssMiB'] for s in samples if ramp+5<=s['seconds']<=seconds]
            record={'kind':kind,'binarySha256':variants[kind]['sha256'],'revision':variants[kind]['revision'],'planSha256':sha(plan),'normalizedPlanSha256':normalized_sha,'index':index,'warmup':warmup,'requests':count,'errors':summary['errors'],'seconds':elapsed,'wallSeconds':time.time()-wall_start,
                    'cpuSeconds':usage.ru_utime+usage.ru_stime,'cpuUsPerRequest':(usage.ru_utime+usage.ru_stime)*1e6/count,**counters.record(count),
                    'averageRssMiB':statistics.mean(steady or [s['rssMiB'] for s in samples]),
                    'peakRssMiB':usage.ru_maxrss/(1024*1024 if platform.system()=='Darwin' else 1024),
                    'summary':summary,'audit':audit}
            records.append(record);(out/'runs.json').write_text(json.dumps(records,indent=2))
            print(json.dumps({k:record[k] for k in ['kind','index','warmup','requests','cpuUsPerRequest','instructionsPerRequest','cyclesPerRequest','averageRssMiB','peakRssMiB']}),flush=True)
        finally:
            server.terminate()
            try:server.wait(timeout=5)
            except subprocess.TimeoutExpired:server.kill();server.wait()
            log.close()
    for kind in labels:run(kind,0,True);time.sleep(args.cooldown)
    for index in range(1,args.pairs+1):
        order=labels if index%2 else labels[::-1]
        if args.variant:
            # Williams design: each build appears once per position and follows every other once.
            order=[labels[(i+index-1)%4] for i in (0,1,3,2)]
        for kind in order:
            run(kind,index);time.sleep(args.cooldown)
    measured=[r for r in records if not r['warmup']]
    fields=['cpuUsPerRequest','instructionsPerRequest','cyclesPerRequest','averageRssMiB','peakRssMiB','requests']
    medians={kind:{field:statistics.median(r[field] for r in measured if r['kind']==kind) for field in fields} for kind in labels}
    tails={kind:{name:statistics.median(row['p99Ms'] for run in measured if run['kind']==kind for row in run['summary']['rows'] if row['kind']=='request' and row['name']==name) for name in sorted({row['name'] for run in measured if run['kind']==kind for row in run['summary']['rows'] if row['kind']=='request'})} for kind in labels}
    result={'requestP99Ms':tails,'medians':medians,'relativePercent':{f:100*(medians[labels[1]][f]/medians[labels[0]][f]-1) for f in fields} if len(labels)==2 else None,'comparisonMode':comparison_metadata['comparisonMode'],'relativePercentDefinition':comparison_metadata['relativePercentDefinition']}
    (out/'comparison.json').write_text(json.dumps(result,indent=2));print(json.dumps(result,indent=2))
if __name__=='__main__':main()
