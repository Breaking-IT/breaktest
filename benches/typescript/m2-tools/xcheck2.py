import sys,subprocess,time,re
sys.path.insert(0,'/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-benchmarks/benches/typescript')
import run
def same_process(cmd,**kw):
    """/usr/bin/time -l launches cmd; read the grandchild's counters with the harness's reader while it lives."""
    p=subprocess.Popen(['/usr/bin/time','-l']+cmd,stderr=subprocess.PIPE,text=True,**kw)
    child=None;c=run.Counters();last=None
    while p.poll() is None:
        if child is None:
            o=subprocess.run(['pgrep','-P',str(p.pid)],capture_output=True,text=True).stdout.split()
            if o:child=int(o[0])
            continue
        c.sample(child);time.sleep(.002)
    err=p.stderr.read()
    ins=int(re.search(r'(\d+)\s+instructions retired',err).group(1));cyc=int(re.search(r'(\d+)\s+cycles elapsed',err).group(1))
    m=re.search(r'([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys',err)
    return c.instructions,c.cycles,ins,cyc,m.groups()
if __name__=='__main__':
    cmd=sys.argv[1:]
    for _ in range(3):
        a,b,ti,tc,t=same_process(cmd)
        print(f'harness reader instr {a} cycles {b} | time -l instr {ti} cycles {tc} | ratio instr {a/ti:.4f} cycles {b/tc:.4f} | real/user/sys {t}')
