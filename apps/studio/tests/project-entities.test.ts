import test from "node:test";
import assert from "node:assert/strict";
import { createEntity, deleteEntity } from "../src/lib/project-entities.ts";
import { newTypeScriptProject, starterFlow } from "../src/lib/new-project.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
test("add project entities, refuse deleting a used flow and remove only the selected profile", () => {
  const config = newTypeScriptProject("Shop"),
    sources = { "": config, "flows/main.ts": starterFlow };
  const flow = {
    ...typescriptOutline(starterFlow).outline[0],
    file: "flows/main.ts",
    detail: "flows/main.ts#default",
  };
  for (const section of ["flows", "headers", "transactions"] as const) {
    const patches = createEntity(sources, [flow], section, "Checkout");
    assert.equal(patches.length, 2);
    assert.match(patches[0].after!, /checkout/i);
  }
  assert.throws(
    () => deleteEntity(sources, flow),
    /Still used at breaktest.config.ts/,
  );
  const added = createEntity(sources, [flow], "tests", "load")[0].after!;
  assert.match(added, /\n        load: \{\n            duration: "1m",\n            flows: \[\n                \{\n                    flow: main,/);
  const next = createEntity(sources, [flow], "profiles", "staging")[0].after!;
  const profile = typescriptOutline(next).outline.find(
    (n) => n.label === "staging",
  )!;
  const result = deleteEntity({ ...sources, "": next }, profile)[0].after!;
  assert.ok(result.includes("default: true") && !result.includes("staging"));
});
