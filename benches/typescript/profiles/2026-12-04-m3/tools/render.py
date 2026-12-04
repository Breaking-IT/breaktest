import json
D='/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-benchmarks/benches/typescript/profiles/2026-12-04-m3/'
J={w:json.load(open(D+w+'-analysis.json')) for w in('mixed','cheap')}
X={w:json.load(open(D+w+'-extra.json')) for w in('mixed','cheap')}
def md(s): return s.replace('|','\\|').replace('{closure}','{closure}')
def threads(w):
    r=['| Thread kind | Threads | Samples | Share |','|---|---:|---:|---:|']
    for t in J[w]['threadKinds']: r.append(f"| {t['kind']} | {t['threads']} | {t['samples']:,} | {t['percent']:.1f}% |")
    return '\n'.join(r)
def cats(w):
    r=['| Category | Samples | Share |','|---|---:|---:|']
    for c in J[w]['categories']: r.append(f"| {c['category']} | {c['samples']:,} | {c['percent']:.1f}% |")
    return '\n'.join(r)
def detail(w,key,n=10):
    c=[c for c in J[w]['categories'] if c['key']==key][0]
    r=['| Function (nearest matching frame) | Share |','|---|---:|']
    for d in c.get('detail',[])[:n]: r.append(f"| `{md(d['name'])}` | {d['percent']:.2f}% |")
    return '\n'.join(r)
def leaf(w,n=40):
    r=['| # | Leaf symbol | Category | Share |','|---:|---|---|---:|']
    for i,d in enumerate(J[w]['topLeaf'][:n],1): r.append(f"| {i} | `{md(d['symbol'])}` | {d['category']} | {d['percent']:.2f}% |")
    return '\n'.join(r)
def ctx(w,k,n=5):
    key={'allocation':'allocation','memmove':'memmove'}[k]
    j=J[w][key]; r=[f"Total {j['percent']:.2f}% of samples. Five largest calling contexts (first caller outside the allocator, copy and `alloc`/`core` wrapper frames):",'','| Caller | Share of all samples |','|---|---:|']
    for d in j['topContexts'][:n]: r.append(f"| `{md(d['caller'])}` | {d['percent']:.2f}% |")
    r.append(''); r.append('By owning category of the stack above the allocator or copy: '+', '.join(f"{o['owner']} {o['percent']:.2f}%" for o in j['byOwner'][:7])+'.')
    return '\n'.join(r)
def incl(w):
    return ', '.join(f"`{d['name']}` {d['percent']:.2f}%" for d in J[w]['bridgeInclusive'])
out={}
for w in('mixed','cheap'):
    out[w+'_threads']=threads(w); out[w+'_cats']=cats(w); out[w+'_leaf']=leaf(w); out[w+'_alloc']=ctx(w,'allocation'); out[w+'_copy']=ctx(w,'memmove')
    out[w+'_sys']=detail(w,'syscalls',6); out[w+'_bridge']=detail(w,'bridge',12); out[w+'_http']=detail(w,'http',10)
    out[w+'_incl']=incl(w)
    out[w+'_samples']=f"{J[w]['runningSamples']:,}"
json.dump(out,open('render.json','w'))
print(out['cheap_threads']); print(out['cheap_sys']); print(out['mixed_incl'])
