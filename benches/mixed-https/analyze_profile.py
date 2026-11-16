#!/usr/bin/env python3
"""Aggregate running Time Profiler samples; inline frame IDs/references are resolved."""
import collections,json,pathlib,sys,xml.etree.ElementTree as ET
path=pathlib.Path(sys.argv[1]);tree=ET.parse(path);ids={e.attrib['id']:e for e in tree.iter() if 'id' in e.attrib}
def resolve(e):return ids[e.attrib['ref']] if 'ref' in e.attrib else e
selfs=collections.Counter();inclusive=collections.Counter();categories=collections.Counter();total=0;threads=collections.Counter();cores=collections.Counter();n=0
for row in tree.findall('.//row'):
 state=resolve(row.find('thread-state')).text
 if state!='Running' or row.find('tagged-backtrace') is None:continue
 w=int(resolve(row.find('weight')).text);stack=resolve(row.find('tagged-backtrace'));names=[resolve(f).get('name','unknown') for f in stack.findall('frame')]
 if not names:continue
 total+=w;n+=1;selfs[names[0]]+=w
 for name in set(names):inclusive[name]+=w
 threads[resolve(row.find('thread')).get('fmt')]+=w
 cores[resolve(row.find('core')).get('fmt')]+=w
 joined=' '.join(names)
 if names[0] in ('__sendto','__recvfrom','kevent','kevent64','__read_nocancel','__write_nocancel','writev','__writev','sendmsg','__sendmsg'):category='socket/event-loop syscalls'
 elif 'miniz_oxide' in joined or 'zlib_rs' in joined or ('http6decode' in joined) or any(x in joined for x in ['inflate', 'crc32', 'MultiGzDecoder']):category='gzip decoding'
 elif 'from_utf8_lossy' in joined or 'Utf8Chunks' in joined or 'run_utf8_validation' in joined or 'str8converts9from_utf8' in joined:category='UTF-8 validation'
 elif 'script' in joined or 'v8::' in joined or 'v8_' in joined:category='scripting/V8'
 elif 'regex' in joined or 'bt_plan7pattern' in joined:category='regex'
 elif 'rustls' in joined or '4ring' in joined or 'ring_core_' in joined or 'aes_' in joined or 'gcm_' in joined:category='TLS/crypto'
 elif 'assert' in joined or 'User5check' in joined or 'is_contained_in' in joined:category='assertions'
 else:category='other HTTP/runtime/system'
 categories[category]+=w
result={'runningSamples':n,'sampleWeightMs':total/1e6,'categoriesPercent':{k:v/total*100 for k,v in categories.most_common()},'topSelfPercent':[(k,v/total*100) for k,v in selfs.most_common(40)],'topInclusivePercent':[(k,v/total*100) for k,v in inclusive.most_common(60)],'coresPercent':{k:v/total*100 for k,v in cores.most_common()},'threadsPercent':{k:v/total*100 for k,v in threads.most_common()}}
(path.parent/'analysis.json').write_text(json.dumps(result,indent=2))
print(json.dumps(result,indent=2))
