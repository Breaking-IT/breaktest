import sys,subprocess,time
sys.path.insert(0,'/Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-benchmarks/benches/typescript')
import run
for n in (1000000,2000000):
    p=subprocess.Popen(['/bin/dd','if=/dev/zero','of=/dev/null','bs=1','count=%d'%n],stderr=subprocess.DEVNULL);c=run.Counters()
    while True:
        pid,st,u=c.wait4(p.pid)
        if pid:break
        time.sleep(.05)
    print(f'dd {n} bytes at bs=1 ({2*n} syscalls): user {u.ru_utime:.3f}s sys {u.ru_stime:.3f}s instr {c.instructions/1e9:.2f}G cycles {c.cycles/1e9:.2f}G  instr/syscall {c.instructions/(2*n):.0f} cycles/syscall {c.cycles/(2*n):.0f}')
