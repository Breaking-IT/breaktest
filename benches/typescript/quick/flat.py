import re,collections,sys
lines=open(sys.argv[1]).read().split('\n')
start=next(i for i,l in enumerate(lines) if l.startswith('Call graph:'))
end=next(i for i,l in enumerate(lines) if l.startswith('Total number in stack'))
tot=collections.defaultdict(int)
stack=[]  # (depth, sym)
for l in lines[start:end]:
    m=re.match(r'^([\s+!:|]*)(\d+)\s+(.*?)\s+\(in ([^)]+)\)',l)
    if not m: continue
    depth=len(m.group(1)); n=int(m.group(2)); sym=m.group(3)
    if sym.startswith('_R'):
        parts=re.findall(r'\d+([A-Za-z_][A-Za-z0-9_]*)',sym)
        sym='::'.join(p for p in parts if len(p)<28)[-80:]
    while stack and stack[-1][0]>=depth: stack.pop()
    # inclusive: add only if the symbol is not already on the stack (avoid recursion double count)
    if not any(s==sym for _,s in stack): tot[sym]+=n
    stack.append((depth,sym))
skip=('start','thread','std::','tokio','main','lang_start','poll','LocalSet','run','pthread')
for sym,n in sorted(tot.items(),key=lambda kv:-kv[1])[:int(sys.argv[2])]:
    print(n,sym[:110])
