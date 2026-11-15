#!/usr/bin/env python3
"""Convert the explicitly supported BreakTest JMX subset; fail on unhandled logic.
Writes a native plan, JS helpers, source mapping and parity inventory. Never edits input.
Requires Node plus the Studio's YAML dependency. No network requests are made.
"""
import argparse, collections, hashlib, json, pathlib, re, subprocess, urllib.parse, zipfile
import xml.etree.ElementTree as ET
from optimize_header_groups import header_sets, optimize

ROOT = pathlib.Path(__file__).resolve().parents[1]

def props(node):
    return {x.get('name'): x.text or '' for x in node if x.tag in ('stringProp','boolProp','intProp','longProp')}

def pairs(tree):
    children=list(tree)
    if len(children)%2: raise ValueError('Unpaired JMX hashTree')
    for i in range(0,len(children),2):
        if children[i+1].tag!='hashTree': raise ValueError('Expected child hashTree')
        yield children[i],children[i+1]

def header_map(node,name):
    out={}
    for e in node.findall(f"collectionProp[@name='{name}']/elementProp"):
        p=props(e);out[p['Header.name']]=p.get('Header.value','')
    return out

def arguments(node):
    return [(props(e).get('Argument.name',e.get('name','')),props(e).get('Argument.value',''),props(e)) for e in node.iter('elementProp') if e.get('elementType') in ('Argument','HTTPArgument')]

def yaml_text(value):
    result=subprocess.run(['node','-e','const fs=require("fs"), y=require("yaml");process.stdout.write(y.stringify(JSON.parse(fs.readFileSync(0,"utf8")),{lineWidth:0}));'],input=json.dumps(value),text=True,capture_output=True,cwd=ROOT/'apps/studio',check=True)
    # Header set names stay on one line: `useHeaders: [a, b]`.
    def one_line(found):
        names=[line.strip()[2:] for line in found.group(2).splitlines()]
        return f"{found.group(1)}useHeaders: [{', '.join(names)}]\n"
    return re.sub(r'^( *)useHeaders:\n((?:\1  - [A-Za-z0-9_.-]+\n)+)',one_line,result.stdout,flags=re.M)

def default_name(url):
    """A request's default name, as the engine has it: the URL as written without its
    query string; a URL with a literal `scheme://host` gives the part after the host."""
    if '://' in url:
        rest=url.split('://',1)[1]
        cut=min((i for i in (rest.find('/'),rest.find('?')) if i>=0),default=None)
        url=rest[cut:] if cut is not None else '/'
    return url.split('?',1)[0] or '/'

class Converter:
    def __init__(self,source,out):
        self.source=source;self.out=out;self.scripts={};self.mapping=[];self.inventory=[];self.notes=[];self.group_by_headers={};self.groups={};self.origins={};self.variables={};self.csv=[];self.counts=collections.Counter()
    def script(self,name,code):
        filename=f'scripts/{name}.js';self.scripts[filename]=code;return {'script':{'file':filename}}
    def group(self,headers):
        if not headers:return None
        signature=tuple(sorted((k.lower(),v) for k,v in headers.items()))
        if signature not in self.group_by_headers:
            name=f'headers-{len(self.groups)+1:03}';self.group_by_headers[signature]=name;self.groups[name]=dict(signature)
        return self.group_by_headers[signature]
    def origin(self,scheme,host,port):
        origin=f'{scheme}://{host}'+(f':{port}' if port else '')
        if origin not in self.origins:
            key='origin_'+re.sub(r'[^a-zA-Z0-9]+','_',host).strip('_');self.origins[origin]=key;self.variables[key]=origin
        return '${'+self.origins[origin]+'}'
    def setup(self):
        constants={};code=['// JMeter user-defined variables are initialized once per virtual user.', 'if (!vars.get("__jmx_initialized")) {', '  function uuid() { return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, c => { const r=Math.floor(Math.random()*16); return (c === "x" ? r : (r&3)|8).toString(16); }); }']
        for name,value in self.variables.items():
            if value=='${__UUID}':code.append(f'  vars.set({json.dumps(name)}, uuid());')
            elif value=='${__strReplace(${__UUID},-,,)}':code.append(f'  vars.set({json.dumps(name)}, uuid().replace(/-/g, ""));')
            elif '${__' in value:raise ValueError(f'Unsupported function in variable {name}')
            else:constants[name]=value
        code+=['  vars.set("__jmx_initialized", "true");','}']
        return constants,self.script('initialize', '\n'.join(code)+'\n')
    def config(self,node):
        p=props(node)
        if node.tag in ('TestPlan','Arguments'):
            for name,value,_ in arguments(node):self.variables[name]=value
        elif node.tag=='CSVDataSet':
            file=pathlib.Path(p['filename']).expanduser();file=file if file.is_absolute() else self.source.parent/file
            if not file.is_file():raise ValueError(f'Missing CSV data file: {file}')
            if p.get('randomOrder')=='true':raise ValueError('Random CSV ordering needs explicit support')
            self.csv.append({'csv':{'file':str(file.resolve()),'variables':p.get('variableNames','').split(',') if p.get('variableNames') else [],'delimiter':p.get('delimiter',','),'sharing':'shared' if p.get('shareMode','shareMode.all')=='shareMode.all' else 'perUser','onEnd':'recycle' if p.get('recycle','true')=='true' else 'stopUser'}})
        elif node.tag=='ConfigTestElement':
            for key in p:
                if p[key] and key not in ('HTTPSampler.connect_timeout','HTTPSampler.response_timeout'):raise ValueError(f'Unhandled shared HTTP setting {key}')
    def extractor(self,node):
        p=props(node);name=p['RegexExtractor.refname'];pattern=p['RegexExtractor.regex'];template=p.get('RegexExtractor.template','$1$');match=p.get('RegexExtractor.match_number','1');headers=p.get('RegexExtractor.useHeaders','false')=='true';required=p.get('RegexExtractor.fail_on_no_match','false')=='true'
        if template!='$1$' or match!='1':raise ValueError(f'Unsupported extractor template/match: {name}')
        value={'regex':pattern}
        if headers:value['source']='responseHeaders'
        if not headers and any(token in pattern for token in ('(?=', '(?!', '(?<')):
            # Reviewed Jsoup-equivalent extraction for the login hidden inputs.
            if pattern.startswith('(?i)<input(?=') and 'name=' in pattern:
                field='state' if 'state' in pattern else 'code' if 'code' in pattern else None
                if field is None:raise ValueError(f'Unreviewed HTML extractor: {name}')
                value={'css':f'input[name="{field}"]','group':'value'}
            else:raise ValueError(f'Regex requires a native equivalent: {name}')
        if not required:value['default']=p.get('RegexExtractor.default','')
        return name,value,None
    def request(self,node,tree,groups,flow,trail):
        p=props(node);self.counts['requests']+=1
        headers=header_map(node,'HTTPSampler.headers');uses=list(groups)
        local=self.group(headers)
        if local:uses.append(local)
        path=p.get('HTTPSampler.path','/');method=p.get('HTTPSampler.method','GET');scheme=p.get('HTTPSampler.protocol','https');host=p.get('HTTPSampler.domain','');port=p.get('HTTPSampler.port','')
        if not host:raise ValueError('Sampler has no explicit host')
        url=path if path.startswith(('http://','https://')) else self.origin(scheme,host,port)+path
        name=node.get('testname',path)
        r={'name':name,'method':method,'url':url,'followRedirects':p.get('HTTPSampler.follow_redirects','false')=='true' or p.get('HTTPSampler.auto_redirects','false')=='true'}
        if not r['followRedirects']:r.pop('followRedirects')
        if r['method']=='GET':r.pop('method')
        # A request is named after its path; a name is written only when it differs.
        if name==default_name(url):r.pop('name')
        if uses:r['useHeaders']=uses
        if p.get('HTTPSampler.contentEncoding'):r['encoding']=p['HTTPSampler.contentEncoding']
        args=arguments(node);raw=p.get('HTTPSampler.postBodyRaw')=='true'
        if raw:r['body']=''.join(value for _,value,_ in args)
        elif args:
            # Preserve encoding flags and duplicate parameter names. Runtime encoding is
            # done by a before script; the engine must not encode the result a second time.
            rows=[{'name':name,'value':value,'encode':a.get('HTTPArgument.always_encode')=='true','equals':a.get('HTTPArgument.use_equals','true')=='true'} for name,value,a in args]
            code='const rows = '+json.dumps(rows)+';\n'
            code+='const render = s => s.replace(/\\$\\{([^}]+)\\}/g, (m,k) => vars.get(k) ?? m);\n'
            code+='const enc = s => encodeURIComponent(s).replace(/%20/g,"+").replace(/[!\'()~]/g,c=>"%"+c.charCodeAt(0).toString(16).toUpperCase());\n'
            code+='const data=rows.map(r=>{const k=render(r.name),v=render(r.value);return (r.encode?enc(k):k)+(r.equals?"=":"")+(r.encode?enc(v):v);}).join("&");\n'
            if method in ('POST','PUT','PATCH','DELETE'):code+='request.body=data;\n';r['headers']={'Content-Type':'application/x-www-form-urlencoded'}
            else:code+='request.url += (request.url.includes("?")?"&":"?")+data;\n'
            hook=self.script(f'arguments-{self.counts["requests"]:04}',code);r.setdefault('before',[]).append(hook)
        post=[]
        for child,sub in pairs(tree):
            if child.get('enabled')=='false':raise ValueError('Disabled request child needs explicit preservation')
            if child.tag=='RegexExtractor':
                name,extract,script=self.extractor(child);self.counts['extractors']+=1
                if extract:r.setdefault('extract',{})[name]=extract
                if script:post.append(script)
            elif child.tag=='ResponseAssertion':
                a=props(child);patterns=[x.text or '' for x in child.findall("collectionProp[@name='Asserion.test_strings']/stringProp")]
                if a.get('Assertion.test_field')!='Assertion.response_data' or a.get('Assertion.test_type')!='16':raise ValueError('Unsupported response assertion mode')
                r.setdefault('assert',[]).extend({'contains':v} for v in patterns);self.counts['assertions']+=1
            elif child.tag=='JSR223PostProcessor':
                source=props(child)
                translations=ROOT/'tools/jmx-translations'
                match=next((f for f in translations.glob('*.groovy') if f.read_text().strip()==source.get('script','').strip()),None)
                if source.get('scriptLanguage')!='groovy' or match is None or source.get('filename'):
                    raise ValueError(f"Groovy script requires a reviewed JavaScript translation: {child.get('testname')}")
                post.append(match.with_suffix('.js').read_text())
                self.counts['groovyScripts']+=1
            else:raise ValueError(f'Unhandled sampler child {child.tag}')
        if post:r['after']=[self.script(f'extract-{self.counts["requests"]:04}','\n'.join(post))]
        self.mapping.append({'flow':flow,'transaction':trail[-1] if trail else None,'name':name,'exchangeId':p.get('BreakTest.recording.exchangeId'),'sourceUrl':f'{scheme}://{host}'+path,'method':method})
        return {'request':r}
    def steps(self,tree,groups,flow,trail=[]):
        out=[];local=list(groups)
        for node,sub in pairs(tree):
            if node.tag=='Arguments':self.config(node)
            if node.tag=='HeaderManager':
                group=self.group(header_map(node,'HeaderManager.headers'))
                if group:local.append(group)
        for node,sub in pairs(tree):
            p=props(node);kind=node.tag
            if node.get('enabled')=='false':raise ValueError(f'Disabled nested element needs explicit preservation: {kind}')
            if kind in ('HeaderManager','Arguments'):continue
            if kind=='HTTPSamplerProxy':out.append(self.request(node,sub,local,flow,trail))
            elif kind=='ParallelController':
                self.counts['parallel']+=1;out.append({'parallel':{'steps':self.steps(sub,local,flow,trail)}})
                # The fork runs 6 at once unless told otherwise; a plan's default is 100.
                concurrency=int(p.get('ParallelController.max_parallel','6'))
                if concurrency!=100:out[-1]['parallel']['maxConcurrency']=concurrency
            elif kind=='TransactionController':
                self.counts['transactions']+=1
                if p.get('TransactionController.pacingMode','Disabled')!='Disabled':raise ValueError('Transaction pacing needs explicit support')
                timing=p.get('TransactionController.timingMode','total_include_timers')
                if timing!='total_include_timers':raise ValueError(f'Unhandled transaction timing {timing}')
                mode=p.get('TransactionController.delayMode','Disabled')
                transaction={'name':node.get('testname'),'steps':self.steps(sub,local,flow,trail+[node.get('testname')])}
                if mode!='Disabled':
                    if mode!='Random':raise ValueError(f'Unhandled transaction delay {mode}')
                    transaction['delay']={'random':{'min':p['TransactionController.delayMin']+'ms','max':p['TransactionController.delayMax']+'ms'}}
                    self.counts['transactionDelays']+=1
                out.append({'transaction':transaction})
            else:raise ValueError(f'Unhandled executable element {kind}')
        return out
    def convert(self):
        raw=self.source.read_bytes()
        xml=zipfile.ZipFile(self.source).read('testplan.jmx') if zipfile.is_zipfile(self.source) else raw
        root=ET.fromstring(xml);threads=[]
        def visit(tree):
            for node,sub in pairs(tree):
                if node.tag=='ThreadGroup':threads.append((node,sub));continue
                self.config(node);visit(sub)
        visit(root.find('hashTree'))
        flows={};tests={}
        for i,(node,tree) in enumerate(threads):
            ident=f'flow-{i+1}';before=self.counts.copy();steps=self.steps(tree,[],ident)
            flows[ident]={'name':node.get('testname'),'steps':steps}
            loop=node.find("elementProp[@name='ThreadGroup.main_controller']");lp=props(loop) if loop is not None else {}
            if lp.get('LoopController.continue_forever')=='true':raise ValueError('Infinite loop needs a bounded test duration')
            # A test per thread group, run by name (`bt run --test flow-1`). The loops end it;
            # `duration` is only the hard stop. A flow's default `onError: stop` ends the
            # iteration at the first failed step.
            users=int(props(node).get('ThreadGroup.num_threads','1'))
            entry={'flow':ident}
            if users>1:entry['stages']=[{'users':users}]
            entry.update({'loops':int(lp.get('LoopController.loops','1')),'newUserEachIteration':True})
            tests[ident]={'duration':'1h','flows':[entry]}
            self.inventory.append({'id':ident,'name':node.get('testname'),'enabled':node.get('enabled')!='false','counts':dict(self.counts-before)})
        constants,setup=self.setup()
        for flow in flows.values():flow['steps']=[setup,*self.csv,*flow['steps']]
        # Written order: tests and profiles first, shared header sets, flows last.
        plan={'version':3,'name':self.source.stem,'tests':tests,'profiles':{'recorded':{'default':True,'variables':constants}},'shared':{'headers':self.groups},'flows':flows}
        original_group_count = len(self.groups)
        plan = optimize(plan)
        self.groups = header_sets(plan)
        self.out.mkdir(parents=True,exist_ok=False)
        for name,code in self.scripts.items():target=self.out/name;target.parent.mkdir(exist_ok=True);target.write_text(code)
        (self.out/'plan.yaml').write_text(yaml_text(plan))
        report={'source':str(self.source),'sha256':hashlib.sha256(raw).hexdigest(),'flows':self.inventory,'groovyScripts':self.counts['groovyScripts'],'javascriptFiles':len(self.scripts),'headerGroups':len(self.groups),'headerGroupsBeforeOptimization':original_group_count,'sourceMapping':self.mapping,'notes':['Original and CSV account file are unchanged.','A plan has no disabled tests: the disabled backup is kept as a test that runs only when named with --test.','A failed step ends the iteration (the flow default onError: stop); the source stopped the whole test.','Transaction delays precede transaction timing, matching BreakTest; Validate skips waits.','Reviewed ticket logging scripts are translated from Groovy to JavaScript; JMeter runtime functions use JavaScript; response-header regex and HTML input extraction are native YAML. Unknown scripts fail conversion for explicit review.','Shared config defaults and validation stop-on-error are preserved; workload defaults are one user and the source loop count.']}
        (self.out/'conversion-report.json').write_text(json.dumps(report,indent=2))
        print(json.dumps({k:report[k] for k in ['flows','groovyScripts','javascriptFiles','headerGroups']},indent=2))

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('source',type=pathlib.Path);parser.add_argument('output',type=pathlib.Path);args=parser.parse_args()
    Converter(args.source.expanduser().resolve(),args.output.expanduser().resolve()).convert()
