#!/usr/bin/env python3
"""Counts which JMeter elements, functions and settings a directory of JMX files uses.

    python3 tools/jmx_survey.py [directory, default ~/jmeter]

Reads plain JMX files and BreakTest ZIP archives. Prints counts only, no file names or contents.
"""
import os,re,sys,zipfile,collections,io
root=os.path.expanduser(sys.argv[1] if len(sys.argv)>1 else '~/jmeter')
files=[]
for d,dn,fn in os.walk(root):
    dn[:]=[x for x in dn if x not in('node_modules','.git','lib','bin','docs','printable_docs','licenses','extras','backups')]
    for f in fn:
        if f.endswith('.jmx'): files.append(os.path.join(d,f))
cls=collections.Counter(); clsfiles=collections.Counter(); fn=collections.Counter(); fnfiles=collections.Counter(); lang=collections.Counter()
props=collections.Counter(); zipped=0; bad=0; total=0
tc=re.compile(rb'testclass="([A-Za-z0-9_.]+)"[^>]*?(?:enabled="(true|false)")?')
fr=re.compile(rb'\$\{__([A-Za-z0-9_]+)')
lr=re.compile(rb'<stringProp name="scriptLanguage">([^<]*)<')
for p in files:
    try:
        b=open(p,'rb').read()
        if b[:2]==b'PK':
            z=zipfile.ZipFile(io.BytesIO(b)); zipped+=1
            n=[x for x in z.namelist() if x.endswith('.jmx')]
            b=z.read('testplan.jmx' if 'testplan.jmx' in z.namelist() else n[0])
        total+=1
    except Exception as e:
        bad+=1; continue
    seen=set(); fseen=set()
    for m in tc.finditer(b):
        c=m.group(1).decode().split('.')[-1]; cls[c]+=1; seen.add(c)
    for c in seen: clsfiles[c]+=1
    for m in fr.finditer(b):
        f=m.group(1).decode(); fn[f]+=1; fseen.add(f)
    for f in fseen: fnfiles[f]+=1
    for m in lr.finditer(b): lang[m.group(1).decode()]+=1
    for key in (b'HTTPSampler.image_parser">true',b'HTTPSampler.concurrentDwn">true',b'HTTPSampler.md5">true',b'HTTPSampler.auto_redirects">true',b'DO_MULTIPART_POST">true',b'HTTPSampler.postBodyRaw">true',b'ThreadGroup.same_user_on_next_iteration">false',b'TransactionController.parent">true',b'HTTPSampler.implementation">Java',b'ThreadGroup.scheduler">true',b'shareMode">shareMode.thread',b'shareMode">shareMode.group',b'recycle">false',b'stopThread">true',b'HTTPSampler.proxyHost">',b'HTTPsampler.embedded_url_re">',b'Sample.scope">',b'Assertion.test_field">Assertion.response_headers',b'Assertion.test_field">Assertion.response_code',b'useHeaders">true',b'useHeaders">URL',b'useHeaders">code',b'match_number">-1',b'match_numbers">-1',b'default_empty_value">true'):
        if key in b: props[key.decode()]+=1
print('files',len(files),'parsed',total,'zipped',zipped,'bad',bad)
print('\nELEMENTS (uses / files)')
for c,n in cls.most_common(): print(f'{n:7} {clsfiles[c]:5}  {c}')
print('\nFUNCTIONS (uses / files)')
for c,n in fn.most_common(): print(f'{n:7} {fnfiles[c]:5}  __{c}')
print('\nSCRIPT LANGUAGES',dict(lang))
print('\nPROPS (files)')
for c,n in props.most_common(): print(f'{n:5}  {c}')
