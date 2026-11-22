import { test } from "node:test";
import assert from "node:assert/strict";
import { importedProject, newSingleFileProject, newTypeScriptProject, starterFlow } from "../src/lib/new-project.ts";
import { typescriptOutline, isTypeScript, typeScriptProjectName } from "../src/lib/typescript-plan.ts";
import { projectLabel } from "../src/lib/recent-plans.ts";

test("a new project is one TypeScript config with a default profile and smoke workload", () => {
  const text = newTypeScriptProject("shop");
  const checked = typescriptOutline(text, "breaktest.config.ts");
  assert.deepEqual(checked.diagnostics, []);
  const of = (kind: string) => checked.outline.filter((n) => n.kind === kind);
  assert.equal(of("flow").length, 0);
  assert.equal(of("request").length, 0);
  assert.equal(of("profile").length, 1);
  assert.equal(of("profile")[0].detail, "default");
  assert.equal(of("test")[0].label, "smoke");
  assert.ok(isTypeScript("breaktest.config.ts") && isTypeScript("untitled.ts"));
});

test("a new project is written the way the recorder writes one", () => {
  const text = newTypeScriptProject("shop");
  assert.match(text,/import main from "\.\/flows\/main"/);
  assert.match(starterFlow,/await vu.get\("\/"\)/);
  assert.ok(!/\t/.test(text));
});

test("a single-file project exports the inline flow used by its smoke test", () => {
  const text = newSingleFileProject("shop");
  assert.doesNotMatch(text, /from "\.\/flows\/main"/);
  assert.match(text, /export const main = flow\(/);
  assert.match(text, /flow: main,/);
  assert.match(text, /"Accept": "\*\/\*"/);
  assert.match(text, /"Accept-Encoding": "gzip, deflate, br, zstd"/);
  assert.deepEqual(typescriptOutline(text, "untitled.ts").diagnostics, []);
});

test("the project name is quoted, and a blank name gets a default", () => {
  assert.ok(newTypeScriptProject('my "shop"\\x').includes('name: "my \\"shop\\"\\\\x",'));
  assert.ok(newTypeScriptProject("").includes('name: "New test",'));
  assert.deepEqual(typescriptOutline(newTypeScriptProject('a "b"'), "breaktest.config.ts").diagnostics, []);
});

test("recent projects use the declared name or the folder when the name is unavailable", () => {
  const path = "/projects/benchmart/breaktest.config.ts";
  assert.equal(projectLabel(path, typeScriptProjectName(newTypeScriptProject("BenchMart Shop"), path)), "BenchMart Shop");
  assert.equal(projectLabel(path, typeScriptProjectName("export default defineProject({ name: title })", path)), "benchmart");
  assert.equal(projectLabel("C:\\projects\\benchmart\\breaktest.config.ts", "breaktest.config.ts"), "benchmart");
  assert.equal(projectLabel("/projects/smoke.ts"), "smoke.ts");
});

test("an imported project runs its flow module, as the desktop import lays it out", () => {
  const { config, flow } = importedProject("Shop", "recorded-shop");
  assert.match(config, /import \{ recordedShop \} from "\.\/flows\/recorded-shop";/);
  assert.match(config, /"recorded-shop": \{/);
  assert.match(config, /flow: recordedShop,/);
  assert.match(flow, /export const recordedShop = flow\(/);
  assert.deepEqual(typescriptOutline(config, "breaktest.config.ts").diagnostics, []);
  assert.deepEqual(typescriptOutline(flow, "flows/recorded-shop.ts").diagnostics, []);
});
