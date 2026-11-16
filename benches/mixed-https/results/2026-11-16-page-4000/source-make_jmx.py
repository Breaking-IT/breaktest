"""Generate the duplicated JMeter transaction from one definition."""
import pathlib, xml.etree.ElementTree as E
HERE=pathlib.Path(__file__).resolve().parent
root=E.Element('jmeterTestPlan',version='1.2',properties='5.0')
def node(parent,tag,name,gui=None):
    n=E.SubElement(parent,tag,guiclass=gui or tag+'Gui',testclass=tag,testname=name,enabled='true')
    return n,E.SubElement(parent,'hashTree')
def prop(n,k,v,kind='stringProp'): E.SubElement(n,kind,name=k).text=str(v)
r=E.SubElement(root,'hashTree'); plan,pt=node(r,'TestPlan','Mixed gzip benchmark','TestPlanGui')
tg,tt=node(pt,'ThreadGroup','Users','ThreadGroupGui')
for k,v in {'num_threads':'${__P(bench.threads,1)}','ramp_time':'${__P(bench.ramp,0)}','duration':'${__P(bench.seconds,12)}','on_sample_error':'continue','pacingMode':'Fixed','fixedPacing':'26000'}.items():prop(tg,'ThreadGroup.'+k,v)
prop(tg,'ThreadGroup.delayedStart','true','boolProp');prop(tg,'ThreadGroup.scheduler','true','boolProp');prop(tg,'ThreadGroup.same_user_on_next_iteration','true','boolProp')
l=E.SubElement(tg,'elementProp',name='ThreadGroup.main_controller',elementType='LoopController',guiclass='LoopControlPanel',testclass='LoopController');prop(l,'LoopController.loops','-1')
def headers(parent,values):
 h,_=node(parent,'HeaderManager','Headers','HeaderPanel');c=E.SubElement(h,'collectionProp',name='HeaderManager.headers')
 for k,v in values.items():
  e=E.SubElement(c,'elementProp',name=k,elementType='Header');prop(e,'Header.name',k);prop(e,'Header.value',v)
headers(tt,{'User-Agent':'benchmark-client','Accept':'application/octet-stream','Accept-Encoding':'gzip'})
script='''int counter = Integer.parseInt(vars.get('counter') ?: '0') + 1
String token = vars.get('token') ?: 'benchmark-token-0123456789'
String stamp = java.time.format.DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(java.time.ZoneOffset.UTC).format(java.time.Instant.now())
int random = java.util.concurrent.ThreadLocalRandom.current().nextInt(1000000)
String encoded = java.util.Base64.getEncoder().encodeToString((token + '|' + counter + '|' + stamp + '|' + random).getBytes(java.nio.charset.StandardCharsets.UTF_8))
vars.put('counter', Integer.toString(counter))
vars.put('stamp', stamp)
vars.put('encoded', encoded)
'''
for g in range(2):
 t,children=node(tt,'TransactionController',f'T{g+1}','TransactionControllerGui');prop(t,'TransactionController.parent','false','boolProp');prop(t,'TransactionController.includeTimers','true','boolProp')
 if g:prop(t,'TransactionController.delayMode','Fixed');prop(t,'TransactionController.fixedDelay','2500')
 for j,kind in enumerate(['large','small4k','small1k']):
  h,c=node(children,'HTTPSamplerProxy',f'T{g+1}-{kind}','HttpTestSampleGui')
  E.SubElement(E.SubElement(h,'elementProp',name='HTTPsampler.Arguments',elementType='Arguments'),'collectionProp',name='Arguments.arguments')
  for k,v in {'domain':'127.0.0.1','port':'18443','protocol':'https','path':f'/request/{g*3+j}','method':'GET','implementation':'HttpClient5','http_protocol':'HTTP/1.1','responseProcessingMode':'response_processing_store_compressed','concurrentPool':'10','max_connections_per_host':'10'}.items():prop(h,'HTTPSampler.'+k,v)
  for k,v in {'use_keepalive':'true','follow_redirects':'false','auto_redirects':'false','concurrentDwn':'true','image_parser':'false'}.items():prop(h,'HTTPSampler.'+k,v,'boolProp')
  if j:
   timer,_=node(c,'ConstantTimer','Think 250ms','ConstantTimerGui');prop(timer,'ConstantTimer.delay',250)
  else:
   pre,_=node(c,'JSR223PreProcessor','Custom code','TestBeanGUI')
   for k,v in {'scriptLanguage':'groovy','cacheKey':'true','script':script}.items():prop(pre,k,v)
   headers(c,{'X-Bench-Encoded':'${encoded}', 'X-Bench-User':'${__threadNum}'})
   regex,_=node(c,'RegexExtractor','Extract first token','RegexExtractorGui')
   for k,v in {'useHeaders':'false','refname':'token','regex':'token=(benchmark-token-[0-9]+)','template':'$1$','default':'NOT_FOUND','match_number':'1'}.items():prop(regex,'RegexExtractor.'+k,v)
   for name,field,value,mode in [('Status','Assertion.response_code','200',8),('Body','Assertion.response_data','END-OF-PAYLOAD',16),('Token','Assertion.variable','benchmark-token-0123456789',8)]:
    a,_=node(c,'ResponseAssertion',name,'AssertionGui');cl=E.SubElement(a,'collectionProp',name='Asserion.test_strings');prop(cl,'0',value)
    prop(a,'Assertion.test_field',field);prop(a,'Assertion.test_type',mode,'intProp')
    if name=='Token':prop(a,'Assertion.scope','variable');prop(a,'Scope.variable','token')
 pc,assets=node(children,'org.apache.jmeter.control.ParallelController',f'T{g+1}-assets','org.apache.jmeter.control.gui.ParallelControllerGui')
 prop(pc,'ParallelController.max_parallel',10,'intProp')
 for i in range(10):
  h,c=node(assets,'HTTPSamplerProxy',f'T{g+1}-asset{i+1:02d}','HttpTestSampleGui')
  E.SubElement(E.SubElement(h,'elementProp',name='HTTPsampler.Arguments',elementType='Arguments'),'collectionProp',name='Arguments.arguments')
  for k,v in {'domain':'127.0.0.1','port':str(18444+i%4),'protocol':'https','path':f'/request/{6+g*10+i}','method':'GET','implementation':'HttpClient5','http_protocol':'HTTP/1.1','responseProcessingMode':'response_processing_store_compressed','concurrentPool':'10','max_connections_per_host':'10'}.items():prop(h,'HTTPSampler.'+k,v)
  for k,v in {'use_keepalive':'true','follow_redirects':'false','auto_redirects':'false','concurrentDwn':'true','image_parser':'false'}.items():prop(h,'HTTPSampler.'+k,v,'boolProp')
E.indent(root); E.ElementTree(root).write(HERE/'plan.jmx',encoding='UTF-8',xml_declaration=True)
