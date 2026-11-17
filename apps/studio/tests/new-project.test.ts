import { test } from "node:test";
import assert from "node:assert/strict";
import { newTypeScriptProject } from "../src/lib/new-project.ts";
import { typescriptOutline, isTypeScript } from "../src/lib/typescript-plan.ts";

test("a new project is one TypeScript config with a flow, a default profile and a test", () => {
  const text = newTypeScriptProject("shop");
  const checked = typescriptOutline(text, "breaktest.config.ts");
  assert.deepEqual(checked.diagnostics, []);
  const of = (kind: string) => checked.outline.filter((n) => n.kind === kind);
  assert.equal(of("flow").length, 1);
  assert.equal(of("flow")[0].label, "Main");
  assert.equal(of("flow")[0].children[0].kind, "request");
  assert.equal(of("profile").length, 1);
  assert.equal(of("profile")[0].detail, "default");
  assert.equal(of("test").length, 1);
  assert.deepEqual(checked.tests, [["load", true]]);
  assert.ok(isTypeScript("breaktest.config.ts") && isTypeScript("untitled.ts"));
});

test("a new project is written the way the recorder writes one", () => {
  const text = newTypeScriptProject("shop");
  assert.ok(text.startsWith('import { defineProject, flow } from "breaktest";\n\nexport const main = flow({ name: "Main" }, async (vu) => {\n    await vu.get("/");\n});\n'), text);
  assert.ok(text.includes('    name: "shop",\n    profiles: { local: { default: true, http: { baseUrl: "http://localhost" } } },\n'), text);
  assert.ok(text.endsWith("});\n"));
  assert.ok(!/\t/.test(text));
});

test("the project name is quoted, and a blank name gets a default", () => {
  assert.ok(newTypeScriptProject('my "shop"\\x').includes('name: "my \\"shop\\"\\\\x",'));
  assert.ok(newTypeScriptProject("").includes('name: "New test",'));
  assert.deepEqual(typescriptOutline(newTypeScriptProject('a "b"'), "breaktest.config.ts").diagnostics, []);
});
