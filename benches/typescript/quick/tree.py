import re,sys
f=sys.argv[1]; root=sys.argv[2]; maxd=int(sys.argv[3]); minn=int(sys.argv[4])
lines=open(f).read().split('\n')
def dem(sym):
    if sym.startswith('_R') or re.match(r'^[A-Za-z0-9]+_\d',sym):
        parts=re.findall(r'\d+([A-Za-z_][A-Za-z0-9_]*)',sym)
        parts=[p for p in parts if not re.fullmatch(r'[A-Za-z0-9]{12,}',p) or '_' in p]
        return '::'.join(parts)[-70:]
    return sym[:90]
on=False; base=None
for l in lines:
    m=re.match(r'^([\s+!:|]*)(\d+)\s+(.*?)\s+\(in ([^)]+)\)',l)
    if not m:
        continue
    depth=len(m.group(1)); n=int(m.group(2)); sym=m.group(3)
    if not on:
        if root in sym and n>500: on=True; base=depth
        else: continue
    elif depth<=base: break
    d=(depth-base)//2
    if d<=maxd and n>=minn: print('  '*d+str(n)+' '+dem(sym))
