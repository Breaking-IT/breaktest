"""Capture live allocations on the mixed HTTP/2 workload using an existing fixture manifest."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import resource
import ssl
import subprocess
import time
import urllib.request

from run import render, sha

parser = argparse.ArgumentParser(description=__doc__)
for name in ['binary', 'server', 'inputs', 'out']:
    parser.add_argument('--' + name, type=Path, required=True)
parser.add_argument('--users', type=int, default=4000)
parser.add_argument('--workers', type=int, default=4)
args = parser.parse_args()
out = args.out.resolve()
out.mkdir(parents=True, exist_ok=False)
resource.setrlimit(resource.RLIMIT_NOFILE, (min(65536, resource.getrlimit(resource.RLIMIT_NOFILE)[1]), resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
inputs = args.inputs.resolve()
ctx = ssl._create_unverified_context()


def stats():
    with urllib.request.urlopen('https://127.0.0.1:18443/__stats', context=ctx, timeout=3) as response:
        return json.load(response)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


with ExitStack() as stack:
    try:
        stats()
    except OSError:
        pass
    else:
        raise RuntimeError('port 18443 already serves a fixture')
    server_log = stack.enter_context((out / 'server.log').open('w'))
    server = subprocess.Popen([args.server, '18443', inputs/'payload.gz', inputs/'small.gz', inputs/'tiny.gz', '-', inputs/'assets.json'],
                              stdout=server_log, stderr=server_log, env=dict(os.environ, BENCH_HTTP_VERSION='2'))
    stack.callback(stop, server)
    for _ in range(100):
        if server.poll() is not None:
            raise RuntimeError('fixture exited')
        try:
            stats()
            break
        except OSError:
            time.sleep(.1)
    template = Path(__file__).with_name('mixed.ts').read_text()
    seconds = 140
    plan = out / 'breaktest.config.ts'
    plan.write_text(render(template, args.users, seconds, 26).replace('DEADLINE', str(int((time.time() + seconds)*1000))))
    stdout = stack.enter_context((out/'stdout.jsonl').open('w'))
    stderr = stack.enter_context((out/'stderr.txt').open('w'))
    command = [str(args.binary.resolve()), '--format', 'json', 'run', str(plan), '--test', 'many', '--workers', str(args.workers), '--insecure', '--quiet']
    child = subprocess.Popen(command, stdout=stdout, stderr=stderr, env=dict(os.environ, MallocStackLogging='1'))
    stack.callback(stop, child)
    time.sleep(65)
    captures = {}
    for name, tool in [('rss', ['ps','-o','rss=','-p',str(child.pid)]),
                       ('vmmap', ['vmmap','-summary',str(child.pid)]),
                       ('allocations',['malloc_history',str(child.pid),'-allBySize']),
                       ('heap',['heap','--showSizes','--sortBySize','--noContent',str(child.pid)])]:
        with (out / (name + '.txt')).open('w') as log:
            captures[name] = subprocess.run(tool, stdout=log, stderr=log, timeout=55).returncode
    code = child.wait(timeout=seconds)
    audit = stats()
    summary = next(v for line in (out/'stdout.jsonl').read_text().splitlines() if line.startswith('{') and (v:=json.loads(line)).get('type')=='summary')
    evidence = dict(command=command, binarySha256=sha(args.binary), users=args.users, workers=args.workers, captureStartSeconds=65, captures=captures, code=code, audit=audit, summary=summary)
    (out/'validation.json').write_text(json.dumps(evidence, indent=2))
    assert code == 0 and summary['errors'] == summary.get('scriptErrors',0) == audit['auditErrors'] == audit['h1Requests'] == 0
    assert summary['requests'] == audit['h2Requests'] == sum(audit['counts']) and audit['auditedUsers'] == args.users
    assert all(value == 0 for value in captures.values()), captures
