#!/usr/bin/env python3
"""Paired YAML/TypeScript benchmark against the audited local mixed HTTPS fixture.
Run only after builds finish: one warmup pair, then >=5 alternating measured pairs.
"""
import argparse, gzip, hashlib, json, os, pathlib, platform, random, resource, ssl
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
def cpu(text):
    days,_,text=text.rpartition('-');value=0.
    for part in text.split(':'):value=value*60+float(part)
    return value+(int(days)*86400 if days else 0)
def add_yaml_baseline_arguments(parser):
    parser.add_argument('--yaml-baseline',type=pathlib.Path,help='compare this baseline binary with --binary, using YAML for both')
    parser.add_argument('--typescript-baseline',type=pathlib.Path,help='compare this baseline binary with --binary, using TypeScript for both')
    parser.add_argument('--baseline-revision',help='git commit used to build --yaml-baseline; required with that option')

def comparison_setup(parser,args):
    if args.yaml_baseline and args.typescript_baseline:parser.error('choose one baseline frontend')
    baseline_binary=args.yaml_baseline or args.typescript_baseline
    if bool(baseline_binary)!=bool(args.baseline_revision):
        parser.error('a baseline binary and --baseline-revision must be supplied together')
    current=subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    binary=args.binary.resolve()
    if baseline_binary:
        try:baseline=subprocess.check_output(['git','rev-parse','--verify',args.baseline_revision+'^{commit}'],cwd=ROOT,text=True,stderr=subprocess.PIPE).strip()
        except subprocess.CalledProcessError:parser.error('--baseline-revision must identify a commit available in this repository')
        frontend='yaml' if args.yaml_baseline else 'typescript'
        variants={'baseline':{'path':baseline_binary.resolve(),'frontend':frontend,'revision':baseline},'current':{'path':binary,'frontend':frontend,'revision':current}}
    else:
        variants={kind:{'path':binary,'frontend':kind,'revision':current} for kind in ['yaml','typescript']}
    digests={}
    for kind,variant in variants.items():
        if not variant['path'].is_file():parser.error(f'{kind} binary does not exist: {variant["path"]}')
        if variant['path'] not in digests:digests[variant['path']]=sha(variant['path'])
        variant['sha256']=digests[variant['path']]
    labels=list(variants)
    metadata={'comparisonMode':('yaml-revision-ab' if args.yaml_baseline else 'typescript-revision-ab') if baseline_binary else 'frontend-ab','binaries':variants,
              'currentRevision':current,'baselineRevision':variants['baseline']['revision'] if baseline_binary else None,
              'relativePercentDefinition':f'100 * ({labels[1]} / {labels[0]} - 1)'}
    return variants,labels,metadata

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
    add_yaml_baseline_arguments(parser)
    args=parser.parse_args()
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
    yaml=(ROOT/'benches/mixed-https/plan.yaml').read_text().replace("version: '1.1'","version: '2'")
    ts=(HERE/'mixed.ts').read_text() if not args.yaml_baseline else None
    (out/'source-yaml.yaml').write_text(yaml)
    if ts is not None:(out/'source-typescript.ts').write_text(ts)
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
              'measurement':'wait4 user+system CPU, maxrss; ps every 0.5s; server audit and protocol counters',
              'backgroundProcesses':subprocess.check_output(['ps','-axo','pid,pcpu,comm'],text=True)}
    metadata.update(comparison_metadata)
    metadata['yamlTemplateSha256']=hashlib.sha256(yaml.encode()).hexdigest()
    metadata['planIdentity']='same YAML template and substitutions; absolute DEADLINE is generated for each run' if args.yaml_baseline else 'matched frontend plans'
    (out/'metadata.json').write_text(json.dumps(metadata,indent=2,default=str))
    capture_source(out)
    (out/'source.diff').write_bytes(subprocess.check_output(['git','diff','--binary'],cwd=ROOT))
    records=[];yaml_inputs={}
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
            frontend=variants[kind]['frontend']
            normalized=(yaml if frontend=='yaml' else ts).replace('HARDSTOP',f'{seconds+15}s').replace('USERS',str(args.users)).replace('RAMP',f'{ramp}s')
            normalized_sha=hashlib.sha256(normalized.encode()).hexdigest()
            if args.yaml_baseline and yaml_inputs.setdefault((warmup,index),normalized_sha)!=normalized_sha:raise RuntimeError('YAML inputs differ within a revision pair')
            source=normalized.replace('DEADLINE',str(deadline))
            plan=run_dir/('plan.yaml' if frontend=='yaml' else 'breaktest.config.ts');plan.write_text(source)
            cmd=[str(variants[kind]['path']),'--format','json','run',str(plan),'--test','many','--workers',str(args.workers),'--insecure','--quiet']
            (run_dir/'command.json').write_text(json.dumps(cmd))
            with open(run_dir/'stdout.jsonl','w') as stdout,open(run_dir/'stderr.txt','w') as stderr:
                proc=subprocess.Popen(cmd,stdout=stdout,stderr=stderr)
                samples=[];started=time.monotonic();wall_start=time.time()
                while True:
                    pid,status,usage=os.wait4(proc.pid,os.WNOHANG)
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
            (run_dir/'usage.json').write_text(json.dumps({'userSeconds':usage.ru_utime,'systemSeconds':usage.ru_stime,'maxRssRaw':usage.ru_maxrss,'maxRssUnit':'bytes' if platform.system()=='Darwin' else 'KiB','elapsedSeconds':elapsed,'wallSeconds':time.time()-wall_start,'exitCode':proc.returncode},indent=2))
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
            record={'kind':kind,'frontend':frontend,'binarySha256':variants[kind]['sha256'],'revision':variants[kind]['revision'],'planSha256':sha(plan),'normalizedPlanSha256':normalized_sha,'index':index,'warmup':warmup,'requests':count,'errors':summary['errors'],'seconds':elapsed,'wallSeconds':time.time()-wall_start,
                    'cpuSeconds':usage.ru_utime+usage.ru_stime,'cpuUsPerRequest':(usage.ru_utime+usage.ru_stime)*1e6/count,
                    'averageRssMiB':statistics.mean(steady or [s['rssMiB'] for s in samples]),
                    'peakRssMiB':usage.ru_maxrss/(1024*1024 if platform.system()=='Darwin' else 1024),
                    'summary':summary,'audit':audit}
            records.append(record);(out/'runs.json').write_text(json.dumps(records,indent=2))
            print(json.dumps({k:record[k] for k in ['kind','index','warmup','requests','cpuUsPerRequest','averageRssMiB','peakRssMiB']}),flush=True)
        finally:
            server.terminate()
            try:server.wait(timeout=5)
            except subprocess.TimeoutExpired:server.kill();server.wait()
            log.close()
    for kind in labels:run(kind,0,True);time.sleep(args.cooldown)
    for index in range(1,args.pairs+1):
        for kind in (labels if index%2 else labels[::-1]):
            run(kind,index);time.sleep(args.cooldown)
    measured=[r for r in records if not r['warmup']]
    fields=['cpuUsPerRequest','averageRssMiB','peakRssMiB','requests']
    medians={kind:{field:statistics.median(r[field] for r in measured if r['kind']==kind) for field in fields} for kind in labels}
    tails={kind:{name:statistics.median(row['p99Ms'] for run in measured if run['kind']==kind for row in run['summary']['rows'] if row['kind']=='request' and row['name']==name) for name in sorted({row['name'] for run in measured if run['kind']==kind for row in run['summary']['rows'] if row['kind']=='request'})} for kind in labels}
    result={'requestP99Ms':tails,'medians':medians,'relativePercent':{f:100*(medians[labels[1]][f]/medians[labels[0]][f]-1) for f in fields},'comparisonMode':comparison_metadata['comparisonMode'],'relativePercentDefinition':comparison_metadata['relativePercentDefinition']}
    (out/'comparison.json').write_text(json.dumps(result,indent=2));print(json.dumps(result,indent=2))
if __name__=='__main__':main()
