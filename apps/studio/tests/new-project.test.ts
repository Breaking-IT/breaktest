import { test } from "node:test";
import assert from "node:assert/strict";
import { newTypeScriptProject } from "../src/lib/new-project.ts";
import { typescriptOutline, isTypeScript } from "../src/lib/typescript-plan.ts";

test("a new project is one TypeScript config with a default profile and nothing else", () => {
  const text = newTypeScriptProject("shop");
  const checked = typescriptOutline(text, "breaktest.config.ts");
  assert.deepEqual(checked.diagnostics, []);
  const of = (kind: string) => checked.outline.filter((n) => n.kind === kind);
  assert.equal(of("flow").length, 0);
  assert.equal(of("request").length, 0);
  assert.equal(of("profile").length, 1);
  assert.equal(of("profile")[0].detail, "default");
  assert.equal(of("test").length, 0);
  assert.ok(isTypeScript("breaktest.config.ts") && isTypeScript("untitled.ts"));
});

test("a new project is written the way the recorder writes one", () => {
  const text = newTypeScriptProject("shop");
  assert.equal(text, 'import { defineProject } from "breaktest";\n\nexport default defineProject({\n    name: "shop",\n    profiles: { local: { default: true } },\n    tests: {},\n});\n');
  assert.ok(!/\t/.test(text));
});

test("the project name is quoted, and a blank name gets a default", () => {
  assert.ok(newTypeScriptProject('my "shop"\\x').includes('name: "my \\"shop\\"\\\\x",'));
  assert.ok(newTypeScriptProject("").includes('name: "New test",'));
  assert.deepEqual(typescriptOutline(newTypeScriptProject('a "b"'), "breaktest.config.ts").diagnostics, []);
});
