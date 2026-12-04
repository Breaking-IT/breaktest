"""List live malloc sites and sizes. Exclude mmap reservations and pthread stack regions."""
import collections, json, pathlib, re, sys, subprocess
tools=pathlib.Path('benches/typescript/profiles/2026-12-04-m3/tools').resolve()
sys.path.insert(0,str(tools))
from load import demangle_all
for dirname in sys.argv[1:]:
    d=pathlib.Path(dirname)
    rows=[]
    for line in (d/'allocations.txt').read_text().splitlines():
        m=re.match(r'(\d+) calls? for (\d+) bytes: (.*)',line)
        if not m: continue
        count,size,stack=m.groups()
        frames=[x.strip().split(') ',1)[-1] for x in stack.split(' | ')]
        if not frames[-1].startswith('_malloc_zone'): continue
        rows.append((int(count),int(size),frames))
    names=demangle_all(set(name for _,_,frames in rows for name in frames))
    out=[]
    totals=collections.Counter()
    for count,size,frames in rows:
        disp=[names.get(name,name) for name in frames]
        # Name the nearest recognisable allocation site; generic allocation frames can sit below it.
        group='other'
        for frame in reversed(disp):
            for token,label in [('LengthDelimitedCodec::decode','h2 length-delimited frame reads'),
                ('Store::insert','h2 stream store'),('Prioritize::queue_frame','h2 send-frame queue'),
                ('DeframerVecBuffer','TLS deframer'),('Recv::recv_data','h2 receive queue'),
                ('Histogram::','recording histograms'),('Client::connect','engine connection setup'),
                ('Context::spawn','Tokio local task'),('HeaderBlock::into_encoding','h2 header encoding'),
                ('v8::','V8 malloc'),('bt_local_db::','local database')]:
                if token in frame:
                    group=label
                    break
            if group!='other': break
        totals[group]+=size
        out.append(dict(count=count,bytes=size,group=group,stack=disp[-12:]))
    out.sort(key=lambda r:r['bytes'],reverse=True)
    (d/'live-sites.json').write_text(json.dumps(dict(totalMallocBytes=sum(r['bytes'] for r in out),top=out[:40],groupBytes=totals),indent=2))
    print(d.name, 'live malloc MiB',round(sum(r['bytes'] for r in out)/2**20,1))
    for r in out[:13]: print(r['count'],round(r['bytes']/2**20,1),' | '.join(r['stack'][-7:-1])[:450])
