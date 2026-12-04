from collections import Counter
import json, sys
from pathlib import Path
sys.path.insert(0,str(Path('benches/typescript/profiles/2026-12-04-m3/tools').resolve()))
from load import load, ALT
samples,_=load(sys.argv[1])
counts=Counter(); details=Counter()
for tid, th, w, frames, core in samples:
    # Nearest named h2 frame on the running stack. Exclude its transport operations.
    names=[name for name,_ in frames]
    first=next((i for i,n in enumerate(names) if n.startswith('h2::')),None)
    if first is None: continue
    h=names[first]
    if any(n.startswith(('rustls::','tokio_rustls::','bt_engine::http::read_ahead','ring::')) for n in names[:first]): continue
    details[(names[0],h)]+=1
    if 'hpack' in h.lower(): group='HPACK'
    elif any(x in h for x in ('frame::','codec::')): group='frame encode/decode'
    elif 'flow_control' in h or 'capacity' in h: group='flow control'
    elif '::streams::' in h: group='stream management'
    elif 'Connection::poll' in h: group='connection poll'
    else: group='other h2'
    counts[group]+=1
result=dict(samples=len(samples),groups=counts,top=[dict(leaf=leaf,h2=nm,samples=n) for (leaf,nm),n in details.most_common(35)])
print(json.dumps(result,indent=2))
