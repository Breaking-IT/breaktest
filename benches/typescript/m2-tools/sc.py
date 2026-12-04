import json,glob,os,sys,collections
W='/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-benchmarks/benches/typescript/results/2026-12-04-m2-syscalls-'
def interp(ticks,t):
    for a,b in zip(ticks,ticks[1:]):
        if a[0]<=t<=b[0]:return a[1]+(b[1]-a[1])*(t-a[0])/(b[0]-a[0])
def one(name,case,lo,hi):
    d=W+name
    rec=[r for r in json.load(open(d+'/runs.json')) if not r['warmup']][0]
    tag=sorted(os.listdir(d)) 
    run=[t for t in tag if os.path.isdir(f'{d}/{t}') and not t.startswith('warmup') and not t.startswith('native-0') and t not in('results',)][0]
    ticks=[]
    for l in open(f'{d}/{run}/stdout.jsonl'):
        if l.startswith('{') and '"tick"' in l:
            v=json.loads(l);ticks.append((v['seconds'],v['requests']))
    wreq=interp(ticks,hi)-interp(ticks,lo)
    key='main' if 'main' in name else 'pr80' if 'pr80' in name else 'pr82'
    files=sorted(glob.glob(f'/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m2/rx-{name}/*.tsv'),key=os.path.getmtime)
    f=files[-1]
    agg=collections.defaultdict(lambda:collections.defaultdict(int))
    for l in open(f).read().splitlines()[1:]:
        p=l.split('\t');addr,scope,op,nm=p[:4];c,b,sh,ag=map(int,p[4:8]);bk=list(map(int,p[8:14]))
        a=agg[(scope,nm)];a['calls']+=c;a['bytes']+=b;a['short']+=sh;a['again']+=ag
        for i,x in enumerate(bk):a[f'b{i}']+=x
    return rec,wreq,agg,len(files)
rows=[]
for name,case,lo,hi in [('main-mixed','mixed',55,107),('pr80-mixed','mixed',55,107),('pr82-mixed','mixed',55,107),('main-cheap','cheap',8,27),('pr82-cheap','cheap',8,27)]:
    rec,wreq,agg,nf=one(name,case,lo,hi)
    print(f'\n== {name}: files {nf}, total requests {rec["requests"]}, windowed requests (ticks {lo}-{hi}s) {wreq:.0f}, instr/req {rec["instructionsPerRequest"]:.0f}')
    print(f'{"op":9s} {"all calls":>12s} {"calls/req":>9s} {"B/call":>8s} {"again/req":>9s} | {"win calls":>11s} {"calls/req":>9s} {"B/call":>8s} {"again/req":>9s} short/call')
    for op in ['recv','readv','recvmsg','read','recvfrom','send','sendto','sendmsg','write','writev','kevent','memcpy','memmove']:
        A=agg.get(('all',op));Wd=agg.get(('window',op))
        if not A and not Wd:continue
        s=f'{op:9s} '
        if A:s+=f'{A["calls"]:12d} {A["calls"]/rec["requests"]:9.4f} {A["bytes"]/max(A["calls"],1):8.0f} {A["again"]/rec["requests"]:9.4f} | '
        else:s+=' '*43+'| '
        if Wd:s+=f'{Wd["calls"]:11d} {Wd["calls"]/wreq:9.4f} {Wd["bytes"]/max(Wd["calls"],1):8.0f} {Wd["again"]/wreq:9.4f} {Wd["short"]/max(Wd["calls"],1):.3f}'
        print(s)
    for op in ['recv','read','readv','recvmsg','recvfrom']:
        Wd=agg.get(('window',op))
        if Wd and Wd['calls']:print(f'  {op} window size buckets (<=1k,4k,8k,16k,32k,>32k): '+' '.join(str(Wd[f"b{i}"]) for i in range(6)))
