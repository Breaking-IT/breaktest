#!/usr/bin/env python3
"""Run rotating diagnostic variants of project/ through the original measurement/validation
harness (run.py --bt-project). No production code or main benchmark inputs are changed.
Stored gzip changes wire size, so it bounds decompression cost rather than perfectly isolating it.
"""
import argparse, pathlib, subprocess, sys
HERE=pathlib.Path(__file__).resolve().parent
SCRIPT_BEGIN='    // BEGIN per-user script work'
SCRIPT_END='    // END per-user script work\n'
EXTRACT='        extract: { token: { regex: "token=(benchmark-token-[0-9]+)" } },\n'
TOKEN_CHECK='            { equals: TOKEN, in: { variable: "token" } },\n'

def variants(original):
    assert all(original.count(marker)==1 for marker in (SCRIPT_BEGIN,SCRIPT_END,EXTRACT,TOKEN_CHECK)),'project/breaktest.config.ts no longer has the ablation markers'
    return {
     'full':original,
     'no-script':original[:original.index(SCRIPT_BEGIN)]+original[original.index(SCRIPT_END)+len(SCRIPT_END):],
     'stored-gzip':original,
     'no-regex':original.replace(EXTRACT,'').replace(TOKEN_CHECK,''),
    }

def write_project(directory,source):
    directory.mkdir()
    (directory/'breaktest.config.ts').write_text(source)
    return directory

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--repeats',type=int,default=2);a=p.parse_args()
    out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
    projects={name:write_project(out/f'{name}-project',source) for name,source in variants((HERE/'project/breaktest.config.ts').read_text()).items()}
    source=(HERE/'run.py').read_text()
    for round in range(a.repeats):
     names=list(projects);names=names[round:]+names[:round]
     for name in names:
      code=source
      if name=='stored-gzip':
       assert 'gzip.compress(body, mtime=0)' in code
       code=code.replace('gzip.compress(body, mtime=0)','gzip.compress(body, compresslevel=0, mtime=0)')
      command=[sys.executable,'-c',f'__file__={str(HERE / "run.py")!r}\n'+code,'--out',str(out/f'round-{round+1}-{name}'),'--tools','bt','--repeats','1','--bt-project',str(projects[name])]
      subprocess.run(command,check=True)

if __name__=='__main__':main()
