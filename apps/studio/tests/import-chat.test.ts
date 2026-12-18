import test from "node:test";
import assert from "node:assert/strict";
import { importKind, k6Prompt, needsImportChat, reportPrompt } from "../src/lib/import-chat.ts";
import type { ImportReport } from "../src/lib/backend.ts";

const empty = (): ImportReport => ({ flows: 2, requests: 9, review: [], manual: [], scripts: [], unsupported: [] });
const project = { tests: ["ShopSimulation"], path: "/work/shop/breaktest.config.ts", summary: "" };

test("a large Gatling migration surfaces the setup choice and points to the exact merged report", () => {
  const report = empty();
  report.sourceFormat = "gatling";
  for (let i = 0; i < 250; i++) {
    const path = `src/Shop.scala:${i}`;
    report.unsupported.push({ path, element: "exec", reason: "custom session code" });
    report.manual.push({ path, element: "exec", status: "todo", reason: `${path} (exec) — custom session code` });
  }
  report.unsupported.push({ path: "Sim.scala:28", element: "setUp", reason: "Restore selection among browse, buy" });
  report.review.push({ path: "Sim.scala:28", element: "setUp", reason: "Review load model" });
  const result = reportPrompt({ ...project, source: "/src/shop v1", module: "/work/shop/flows/gatling-shop-2", report });
  for (const text of ["Gatling migration", "/src/shop v1", project.path, "ShopSimulation", "9 requests", "2 flows",
    "imports/gatling-shop-2/import-report.json", "Review load model", "Sim.scala:28", "browse, buy",
    "×250", "bt check", "Do not execute the source"]) assert.ok(result.includes(text), text);
  assert.equal(result.split("custom session code").length, 2);
  assert.ok(result.length < 3000);
  assert.ok(needsImportChat(report));
});

test("JMeter drafts skip disabled and completed work, including stale script findings", () => {
  const report = empty();
  assert.equal(needsImportChat(report), false);
  report.manual.push({ status: "leftOut", path: "old", element: "sampler", reason: "Old request, disabled" });
  report.manual.push({ status: "translated", path: "old", element: "JSR223Sampler",
    reason: 'translate the JSR223 sampler "Sign" (groovy, 2 lines) from scripts/done.groovy; it ran before this request' });
  report.review.push({ path: "old", element: "JSR223Sampler", reason: "the script is not translated: the original is in scripts/done.groovy, and a TODO marks where it ran" });
  assert.equal(needsImportChat(report), false);
  report.manual.push({ status: "todo", path: "Pay", element: "BeanShell", file: "flows/pay.ts", reason: "Translate scripts/pay.bsh" });
  assert.ok(needsImportChat(report));
  const result = reportPrompt({ ...project, source: "Shop.JMX", report });
  assert.match(result, /JMeter migration/);
  assert.match(result, /flows\/pay.ts/);
  assert.match(result, /scripts\/pay.bsh/);
  assert.match(result, /"import-report.json"/);
  assert.doesNotMatch(result, /done.groovy|Old request/);
});

test("NeoLoad archives and projects include approximations and the correct Windows namespace", () => {
  const report = empty();
  report.manual.push({ path: "Sign in", element: "timer", status: "approximated", reason: "Confirm pacing" });
  const input = { ...project, source: "Store.zip", module: "C:\\work\\flows\\neoload-store", report };
  assert.equal(importKind({ ...input, source: "Store.nlp" }), "NeoLoad");
  assert.ok(needsImportChat(report));
  const result = reportPrompt(input);
  assert.match(result, /NeoLoad migration/);
  assert.match(result, /imports\/neoload-store\/import-report.json/);
  assert.match(result, /Confirm pacing/);
});

test("k6 separates actionable conversion notes from informational findings", () => {
  const input = { project: project.path, source: "/src/cart.js", module: "/work/shop/flows/k6Cart.ts", tests: ["k6Cart-ui"], notes: ["info (line 3): converted"] };
  assert.equal(k6Prompt(input), null);
  const prompt = k6Prompt({ ...input, notes: [...input.notes, "warning (line 8): screenshot omitted", "Review thresholds"] })!;
  for (const text of ["k6 migration", input.project, input.source, input.module, "k6Cart-ui", "line 8", "Review thresholds"]) assert.ok(prompt.includes(text), text);
  assert.doesNotMatch(prompt, /line 3|import-report.json/);
});
