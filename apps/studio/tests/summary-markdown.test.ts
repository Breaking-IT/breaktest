import test from "node:test";
import assert from "node:assert/strict";
import { renderSummary } from "../src/lib/summary-markdown.ts";

test("summary renders findings, tables and code without loading external content", () => {
  const html = renderSummary("## Findings\n\n- **Fast** `GET`\n\n| Metric | Value |\n|---|---|\n| p95 | 320 ms |");
  assert.match(html, /<h2>Findings<\/h2>/);
  assert.match(html, /<li><strong>Fast<\/strong> <code>GET<\/code>/);
  assert.match(html, /<td>320 ms<\/td>/);
  const unsafe = renderSummary('<script>alert(1)</script> ![image](https://example.com/image) [link](javascript:alert(1))');
  assert.doesNotMatch(unsafe, /<(script|img|a)\b/i);
  assert.match(unsafe, /&lt;script&gt;/);
});
