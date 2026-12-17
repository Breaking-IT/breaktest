import {test} from 'node:test';
import assert from 'node:assert/strict';
import {renderChatMarkdown} from '../src/lib/chat-markdown.ts';

test('renders headings, emphasis, lists, tables and fenced code',()=>{
  const html=renderChatMarkdown('# Result\n\n**Passed** and `inline`\n\n- one\n- two\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```yaml\nname: Test\n```');
  for(const tag of ['<h1>','<strong>','<code>','<ul>','<table>','<pre>'])assert.ok(html.includes(tag),tag);
  assert.ok(html.includes('language-yaml'));
});
test('untrusted HTML, executable URLs and images cannot execute or load',()=>{
  const html=renderChatMarkdown('<script>alert(1)</script>\n<img src=x onerror=alert(1)>\n\n[bad](javascript:alert(1)) ![tracking](https://example.com/pixel) [file](file:///tmp/a)');
  assert.ok(!/<script|<img|href="(?:javascript|file):/.test(html));
  assert.ok(html.includes('&lt;script&gt;'));
});
test('safe links stay isolated and partial streamed Markdown renders',()=>{
  const html=renderChatMarkdown('[docs](https://example.com)\n\n**partial');
  assert.ok(html.includes('rel="noopener noreferrer"'));
  assert.ok(html.includes('target="_blank"'));
  assert.ok(html.includes('**partial'));
});

const chart = {type:'bar',title:'Latency (ms)',labels:['Login','Cart'],series:[
  {name:'Baseline',values:[10,20]}, {name:'Current',values:[60,80]}
]};
const visual = (data:unknown) => renderChatMarkdown('```bt-chart\n'+JSON.stringify(data)+'\n```');

test('comparison bars share a zero baseline and scale, trends include exact values',()=>{
  const bars=visual(chart);
  assert.match(bars, /<figcaption>Latency \(ms\)<\/figcaption>/);
  assert.match(bars, /width="12.5%"/);
  assert.match(bars, /width="100%"/);
  const line=visual({...chart,type:'line'});
  assert.equal(line.match(/<polyline/g)?.length,2);
  assert.ok(line.includes('Cart · Current: 80'));
  assert.ok(line.includes('<summary>View values</summary>'));
  assert.doesNotMatch(visual({...chart,series:[{name:'Failures',values:[0,0]}]}), /NaN|Infinity/);
});

test('malformed, incomplete and oversized charts stay code and labels are escaped',()=>{
  for(const data of [null,{}, {...chart,labels:['Login']}, {...chart,type:'html'},
    {...chart,series:Array(5).fill(chart.series[0])}, {...chart,labels:Array(25).fill('a'),series:[{name:'b',values:Array(25).fill(1)}]},
    ...[-1,null,'3',{}].map(v=>({...chart,series:[{name:'b',values:[0,v]}]}))]){
    assert.match(visual(data), /<pre>/);
  }
  assert.match(renderChatMarkdown('```bt-chart\n{"type":"bar"'), /<pre>/);
  const attack='<img src=x onerror=alert(1)>';
  const html=visual({type:'line',title:attack,labels:[attack,'b'],series:[{name:attack,values:[0,1]}]});
  assert.ok(html.includes('&lt;img'));
  assert.doesNotMatch(html,/<img/);
});

test('ordinary SVG, document declarations and oversized visual blocks remain escaped code',()=>{
  for(const block of ['svg\n<svg/>','bt-image\n<!DOCTYPE svg><svg/>','bt-image\n<svg>'+ 'x'.repeat(16384)+'</svg>']){
    const html=renderChatMarkdown('```'+block+'\n```');
    assert.match(html, /<pre>/);
    assert.doesNotMatch(html,/<svg|<img|<!DOCTYPE/);
  }
});
