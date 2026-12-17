import { test } from "node:test";
import assert from "node:assert/strict";
import { chatFocus, evidenceTarget, fileReference, progressSummary } from "../src/lib/chat-ux.ts";
import { renderChatMarkdown } from "../src/lib/chat-markdown.ts";

test("Studio references produce only navigation targets and preserve names and lines", () => {
  assert.deepEqual(evidenceTarget("studio:file/flows/Log%20in.ts:18"), {
    params: { file: "flows/Log in.ts", line: 18 },
  });
  assert.deepEqual(evidenceTarget("studio:flow/Sign%20in"), { params: { flow: "Sign in" } });
  assert.deepEqual(evidenceTarget("studio:compare/a/b"), { params: { compare: ["a", "b"] } });
  assert.deepEqual(evidenceTarget("studio:run/a"), { params: { run: "a" } });
  assert.deepEqual(evidenceTarget("studio:result/0/GET%20/cart"), {
    params: { result: 0 },
    name: "GET /cart",
  });
  assert.deepEqual(evidenceTarget("studio:transaction/a/Add%20item"), {
    params: { run: "a" },
    dashboard: { kind: "transaction", name: "Add item" },
  });
  assert.deepEqual(evidenceTarget("studio:errors/a/GET%20/cart"), {
    params: { run: "a" },
    dashboard: { kind: "errors", name: "GET /cart" },
  });
  for (const invalid of [
    "file:///tmp/x",
    "studio:run/",
    "studio:file/%2e%2e/a",
    "studio:file//etc/passwd",
    "studio:file/a:0",
    "studio:file/%FF",
    "studio:file/a%0A",
    "studio:result/2",
    "studio:compare/a",
    "studio:validate/all",
    "studio:stop/a",
    "studio:__proto__/x",
  ]) {
    assert.equal(evidenceTarget(invalid), null, invalid);
  }
});

test("changed files link to the project file on every platform", () => {
  for (const file of ["flows/Log in.ts", "flows\\Log in.ts"]) {
    assert.deepEqual(evidenceTarget(fileReference(file)), { params: { file: "flows/Log in.ts" } }, file);
  }
  // References cannot carry a colon in a file name, or traverse out of the project.
  assert.equal(evidenceTarget(fileReference("data/a:12.csv")), null);
  assert.equal(evidenceTarget(fileReference("..\\secret.ts")), null);
});

test("references never become OS links and nested code does not add a second control", () => {
  const html = renderChatMarkdown(
    "[source](studio:file/flows/a.ts:9) `flows/main.ts` [`tests/t.ts`](https://example.com) [bad](studio:validate/all)",
  );
  assert.equal(html.match(/data-evidence=/g)?.length, 2);
  assert.match(html, /data-evidence="studio:file\/flows\/a.ts:9"/);
  assert.doesNotMatch(html, /href="studio:|data-evidence="studio:validate/);
  assert.match(html, /rel="noopener noreferrer"><code>tests\/t.ts<\/code><\/a>/);
});

test("copy controls cover code and tables, but not inline code or rendered charts", () => {
  const html = renderChatMarkdown("`x`\n\n```ts\nconst a=1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |");
  assert.equal(html.match(/data-copy="code"/g)?.length, 1);
  assert.equal(html.match(/data-copy="table"/g)?.length, 1);
});

test("context follows the active pane, comparison order and zoom", () => {
  const run = { name: "Morning", test: "Load", id: "a", status: "finished" };
  assert.equal(chatFocus({ section: "design" }, "main.ts", "Login").label, "main.ts · Login");
  assert.equal(
    chatFocus({ section: "run", run: { state: "running", test: "Load", range: [0, 50] } }, "").label,
    "Load · running · 0–50 s",
  );
  assert.equal(
    chatFocus({ section: "results", results: { shown: "run", run, range: [5, 9] } }, "").label,
    "Morning · 5–9 s",
  );
  assert.equal(
    chatFocus(
      { section: "results", results: { shown: "comparison", compare: [run, { ...run, name: "Evening" }] } },
      "",
    ).label,
    "Morning vs Evening",
  );
});

test("progress counts individual tools and exposes failures", () => {
  assert.equal(
    progressSummary({ activity: [{ status: "failed", id: "1", label: "check" }] }, 2),
    "1 tool call · 2 updates · 1 failed",
  );
});
