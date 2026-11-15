#!/usr/bin/env python3
"""Offline smoke test of a converted JMX using its embedded recorded responses.
This exercises scripts/extractors/assertions, not live server or cookie correctness.
Never sends requests to the recorded hosts. Writes evidence next to the converted plan.
"""
import argparse, base64, collections, http.server, json, pathlib, subprocess, threading, zipfile
from convert_breaktest_jmx import ROOT, yaml_text

def replay(source, directory, binary):
    report=json.loads((directory/'conversion-report.json').read_text())
    plan=json.loads(subprocess.check_output(['node','-e','console.log(JSON.stringify(require("yaml").parse(require("fs").readFileSync(process.argv[1],"utf8"))))',str(directory/'plan.yaml')],cwd=ROOT/'apps/studio'))
    archive=zipfile.ZipFile(source);exchanges={}
    for name in archive.namelist():
        if name.startswith('recordings/captures/') and name.endswith('/exchanges.json'):
            exchanges.update({e['id']:e for e in json.loads(archive.read(name))['exchanges']})
    responses={};missing=[];seen=collections.Counter();lock=threading.Lock()
    mapping=iter(report['sourceMapping'])
    def visit(steps):
        for step in steps:
            if 'request' in step:
                r=step['request'];m=next(mapping);key=str(len(responses));e=exchanges.get(m['exchangeId'])
                if e is None:missing.append(m['name']);continue
                res=e['response'];content=res.get('content',{});ref=content.get('_breaktestBodyRef')
                body=archive.read(ref) if ref else content.get('text','').encode()
                if not ref and content.get('encoding')=='base64':body=base64.b64decode(body)
                responses[key]=(res,body,m['method']);r.setdefault('headers',{})['X-BreakTest-Replay']=key
            for kind in ('transaction','parallel'):
                if kind in step:visit(step[kind]['steps'])
    for flow in plan['flows'].values():visit(flow['steps'])
    if missing:raise ValueError(f'{len(missing)} requests have no recording; first: {missing[:3]}')
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version='HTTP/1.1'
        def log_message(self,*args):pass
        def handle_request(self):
            self.rfile.read(int(self.headers.get('Content-Length','0')))
            key=self.headers.get('X-BreakTest-Replay');res,body,method=responses[key]
            if self.command!=method:raise ValueError('Converted HTTP method differs from source')
            with lock:seen[key]+=1
            self.send_response(res['status'] if res['status'] >= 100 else 502)
            for h in res.get('headers',[]):
                if h['name'].lower() not in ('content-encoding','content-length','transfer-encoding','connection','set-cookie') and not h['name'].startswith(':'):
                    self.send_header(h['name'],h['value'])
            self.send_header('Content-Length',str(len(body)));self.end_headers()
            if self.command!='HEAD':self.wfile.write(body)
        do_GET=do_POST=do_OPTIONS=do_PUT=do_PATCH=do_DELETE=do_HEAD=handle_request
    class Server(http.server.ThreadingHTTPServer):
        request_queue_size=256
        daemon_threads=True
    server=Server(('127.0.0.1',0),Handler);thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
    for profile in plan['profiles'].values():
        for key in profile.get('variables',{}):
            if key.startswith('origin_'):profile['variables'][key]=f'http://127.0.0.1:{server.server_port}'
    # Continue after unavailable recorded resources to exercise the entire flow.
    for flow in plan['flows'].values():flow['onError']='continue'
    # Validation without --test runs every flow; replay the first thread group that was enabled.
    active=next((f['id'] for f in report['flows'] if f.get('enabled',True) and f['id'] in plan.get('tests',{})),None)
    path=directory/'replay.yaml';path.write_text(yaml_text(plan))
    try:
        result=subprocess.run([str(binary),'validate',str(path),'--events',*(['--test',active] if active else [])],capture_output=True,text=True,timeout=120)
        (directory/'replay-events.jsonl').write_text(result.stdout)
        (directory/'replay-stderr.log').write_text(result.stderr)
        evidence={'exitCode':result.returncode,'requestsServed':sum(seen.values()),'uniqueRequestsServed':len(seen),'offline':True,'unavailableRecordedResponses':sum(1 for key in seen if responses[key][0]['status'] < 100),'onErrorOverride':'continue (replay only)','limitations':'Recorded response playback verifies execution and correlations against captured data, not live server behavior, cookie domains, or outgoing payload equivalence.'}
        (directory/'replay-report.json').write_text(json.dumps(evidence,indent=2));print(json.dumps(evidence))
        return result.returncode
    finally:server.shutdown();server.server_close();path.unlink(missing_ok=True)

if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('source',type=pathlib.Path);p.add_argument('directory',type=pathlib.Path);p.add_argument('--binary',type=pathlib.Path,default=ROOT/'target/debug/bt');a=p.parse_args();raise SystemExit(replay(a.source.expanduser().resolve(),a.directory.expanduser().resolve(),a.binary.resolve()))
