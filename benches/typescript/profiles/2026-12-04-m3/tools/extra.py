import sys,collections,json,pathlib
sys.path.insert(0,'.')
from load import load, ALT
sys.argv_ = sys.argv
wl,path=sys.argv[1],sys.argv[2]
samples,_=load(path); N=len(samples)
def caller(frames,skip_first=1):
    for nm,bn in frames[skip_first:]:
        if nm.startswith(('bt_engine::','h2::','bt_writer_db','bt_local_db','rustls','http::','url::','idna','tokio')) or 'bt_engine' in ALT.get(nm,''):
            return nm[-90:]
    return '(none)'
out={}
def group(title,pred,skip=1,top=8):
    c=collections.Counter(); t=0
    for tid,tn,w,fr,core in samples:
        if pred(fr[0][0]):
            t+=1; c[caller(fr,skip)]+=1
    out[title]={'percent':t/N*100,'callers':[(k,v/N*100) for k,v in c.most_common(top)]}
group('SipHash (sip::Hasher::write / hash_one)',lambda n:'sip::Hasher' in n or 'hash_one' in n)
group('clock reads (mach_absolute_time, clock_gettime*)',lambda n:n in('mach_absolute_time','clock_gettime','clock_gettime_nsec_np','mach_timebase_info') or n.endswith('Timespec::sub_timespec') or n.endswith('Timespec::now') or n.endswith('Instant::now'),top=10)
group('pthread_mutex_lock/unlock',lambda n:n.startswith('pthread_mutex'))
group('memcmp',lambda n:n=='_platform_memcmp')
group('drop_glue leaf',lambda n:n=='core::ptr::drop_glue')
gc=collections.Counter()
for tid,tn,w,fr,core in samples:
    for nm,bn in fr:
        if any(k in nm for k in ('Scavenger::Process','ScavengerJob','MarkCompact','MinorMark','CollectGarbage','Sweeper','ConcurrentMarking','PerformGarbageCollection')):
            gc[nm[:70]]+=1;break
out['v8 gc frames (inclusive, first match)']=[(k,v/N*100) for k,v in gc.most_common(8)]
# writer thread top inclusive-ish leaf
wr=collections.Counter()
for tid,tn,w,fr,core in samples:
    if tn.startswith('bt-db-writer'): wr[fr[0][0][:60]]+=1
out['bt-db-writer leaf top']=[(k,v/N*100) for k,v in wr.most_common(6)]
# libz: parents
lz=collections.Counter()
for tid,tn,w,fr,core in samples:
    if fr[0][1].startswith('libz'):
        lz[' < '.join(f[0][-40:] for f in fr[1:4])]+=1
out['libz leaf parents']=[(k,v/N*100) for k,v in lz.most_common(4)]
# recvfrom/kevent/sendto/writev callers
for sc in ('__recvfrom','kevent','__sendto','writev'):
    group('syscall '+sc,lambda n,sc=sc:n==sc,top=5)
print(json.dumps(out,indent=1))
pathlib.Path('out/%s-extra.json'%wl).write_text(json.dumps(out,indent=1))
