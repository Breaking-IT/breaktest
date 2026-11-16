#!/usr/bin/env python3
"""Run rotating diagnostic variants through the original measurement/validation harness.
No production code or main benchmark inputs are changed. Stored gzip changes wire size,
so it bounds decompression cost rather than perfectly isolating it.
"""
import argparse, pathlib, subprocess, sys
HERE=pathlib.Path(__file__).resolve().parent
p=argparse.ArgumentParser();p.add_argument('--out',type=pathlib.Path,required=True);p.add_argument('--repeats',type=int,default=2);a=p.parse_args()
out=a.out.resolve();out.mkdir(parents=True,exist_ok=False)
original=(HERE/'plan.yaml').read_text()
variants={
 'full':original,
 'no-script':original[:original.index('      - script:')]+original[original.index('      - request:'):],
 'stored-gzip':original,
 'no-regex':original.replace("          extract:\n            token: {regex: 'token=(benchmark-token-[0-9]+)'}\n",'').replace('            - {equals: benchmark-token-0123456789, in: {variable: token}}\n',''),
}
source=(HERE/'run.py').read_text()
for round in range(a.repeats):
 names=list(variants);names=names[round:]+names[:round]
 for name in names:
  plan=out/f'{name}.yaml';plan.write_text(variants[name])
  code=source.replace('(HERE / "plan.yaml").read_text()',f'pathlib.Path({str(plan)!r}).read_text()')
  if name=='stored-gzip':code=code.replace('gzip.compress(body, mtime=0)','gzip.compress(body, compresslevel=0, mtime=0)')
  command=[sys.executable,'-c',f'__file__={str(HERE / "run.py")!r}\n'+code,'--out',str(out/f'round-{round+1}-{name}'),'--tools','bt','--repeats','1']
  subprocess.run(command,check=True)
