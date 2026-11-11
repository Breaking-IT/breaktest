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
