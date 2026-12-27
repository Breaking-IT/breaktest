import { test } from "node:test";
import assert from "node:assert/strict";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { formModel, applyForm, usedTags } from "../src/lib/typescript-forms.ts";
import { removeTag, setTag, suggestedKeys, suggestedValues, tagKeyProblem, type Tags } from "../src/lib/tags.ts";

const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const pick = (text: string, label: string) => all(typescriptOutline(text).outline).find((n) => n.label.endsWith(label));
const model = (text: string, label: string, config?: string) => formModel(text, pick(text, label), { config })!;
/** Sets the tags of an item as the tag editor does. */
function retag(text: string, label: string, change: (tags: Tags) => Tags | undefined): string {
  const node = pick(text, label), form = formModel(text, node)!, data = structuredClone(form.data) as any;
  const item = form.path.reduce((at, key) => at[key], data), next = change(item.tags ?? {});
  if (next) item.tags = next; else delete item.tags;
  return applyForm(text, text, node, data);
}
const script = (flow: string, transaction: string, request: string) => `import { flow } from "breaktest";
export default flow({ name: "Shop"${flow} }, async (vu) => {
    await vu.transaction("Pay", async () => {
        await vu.get("/pay"${request});
    }${transaction});
});
`;
const plain = script("", "", "");

test("the first tag of a flow, transaction and request is added, and the last one leaves nothing behind", () => {
  const add = (tags: Tags) => setTag(tags, "team", "web"), drop = (tags: Tags) => removeTag(tags, "team");
  const flow = script(', tags: { team: "web" }', "", ""), transaction = script("", ', { tags: { team: "web" } }', "");
  assert.equal(retag(plain, "Shop", add), flow);
  assert.equal(retag(flow, "Shop", drop), plain);
  assert.equal(retag(plain, "Pay", add), transaction);
  assert.equal(retag(transaction, "Pay", drop), plain);
  const request = retag(plain, "/pay", add);
  assert.match(request, /vu\.get\("\/pay", \{\s+tags: \{ team: "web" \},\s+\}\)/);
  assert.doesNotMatch(retag(request, "/pay", drop), /tags/);
});

test("an edit changes one tag and leaves the other options, comments and code alone", () => {
  const tags = (region: string) => `tags: {
            team: "web", // who owns it
            region: ${region},
        },`;
  const cases: [string, string][] = [
    [script("", `, {\n        timing: "sumSamples",\n        ${tags("vu.vars.region")}\n    }`, ""), "Pay"],
    [script("", "", `, {\n        name: "/pay",\n        ${tags("vu.vars.region")}\n    }`), "/pay"],
    [script(`, ${tags("region")}`, "", ""), "Shop"],
  ];
  for (const [text, label] of cases) {
    assert.equal(retag(text, label, (t) => setTag(t, "team", "shop", { from: "team" })), text.replace('team: "web"', 'team: "shop"'), label);
    assert.equal(retag(text, label, (t) => setTag(t, "squad", "web", { from: "team" })), text.replace("team:", "squad:"), label);
    const added = retag(text, label, (t) => setTag(t, "service.name", "pay"));
    assert.match(added, /region,\n\s+"service\.name": "pay",\n/, label);
    assert.match(added, /\/\/ who owns it/, label);
  }
  const both = script("", ', { timing: "sumSamples", tags: { team: "web" } }', "");
  assert.equal(retag(both, "Pay", (t) => removeTag(t, "team")), script("", ', { timing: "sumSamples" }', ""));
  assert.equal(retag(script("", ', { timing: "sumSamples" }', ""), "Pay", (t) => setTag(t, "team", "web")), both);
});

test("a tag value can use a variable", () => {
  const text = retag(plain, "Pay", (tags) => setTag(tags, "region", "${vu.vars.region}"));
  assert.equal(text, script("", ", { tags: { region: vu.vars.region } }", ""));
  assert.deepEqual((model(text, "Pay").data as any).transaction.tags, { region: "${vu.vars.region}" });
});

test("tags set by code are shown and never written over", () => {
  const cases: [string, string, string][] = [
    [script("", ", { tags: { ...common } }", ""), "Pay", "{ ...common }"],
    [script("", ", options", ""), "Pay", "options"],
    [script("", ", { tags }", ""), "Pay", "tags"],
    [script("", "", ", { tags: { ...common } }"), "/pay", "{ ...common }"],
    [script("", "", ", { tags }"), "/pay", "tags"],
    [script(", tags: { ...common }", "", ""), "Shop", "{ ...common }"],
  ];
  for (const [text, label, code] of cases) {
    assert.equal(model(text, label).computed?.tags, code, text);
    assert.throws(() => retag(text, label, () => ({ team: "web" })), /code view/, text);
  }
});

test("the form lists the tags that already apply, outermost first", () => {
  const config = `import { defineProject } from "breaktest";
export default defineProject({ tags: { team: "web", build }, tests: {} });`;
  const text = script(', tags: { team: "shop" }', ", { tags: { step: `pay-${n}` } }", "");
  const project = [{ key: "team", value: "web", source: "Project" }, { key: "build", value: "build", source: "Project" }];
  const flow = { key: "team", value: "shop", source: "Flow" };
  assert.deepEqual(model(text, "Shop", config).inheritedTags, project);
  assert.deepEqual(model(text, "Pay", config).inheritedTags, [...project, flow]);
  assert.deepEqual(model(text, "/pay", config).inheritedTags, [...project, flow, { key: "step", value: "`pay-${n}`", source: "Transaction Pay" }]);
});

test("tag names and values follow the limits of the results database", () => {
  for (const key of ["service", "_x", "a.b-c_1", "k".repeat(64)]) assert.equal(tagKeyProblem(key), "", key);
  for (const key of ["", "1a", "a b", "é", "k".repeat(65), "time", "status", "run_id"]) assert.notEqual(tagKeyProblem(key), "", key);
  assert.throws(() => setTag({ a: "1", b: "2" }, "b", "1", { from: "a" }), /already set/);
  assert.throws(() => setTag({}, "a", "é".repeat(513)), /1024 bytes/);
  const full = Object.fromEntries(Array.from({ length: 64 }, (_, i) => [`k${i}`, ""]));
  assert.throws(() => setTag(full, "one_more", ""), /at most 64/);
  assert.equal(setTag(full, "k0", "x", { from: "k0" }).k0, "x");
  // A name from the code that breaks the rules can still get another value.
  assert.deepEqual(setTag({ status: "a" }, "status", "b", { from: "status" }), { status: "b" });
});

test("a flow's tag cannot use a user's variables", () => {
  for (const value of ["${vu.vars.region}", "x-${ vu.id }"]) assert.throws(() => setTag({}, "a", value, { fixed: true }), /before users start/, value);
  for (const value of ["${env.region}", "$${vu}", "vu", "${my.vu}"]) assert.equal(setTag({}, "a", value, { fixed: true }).a, value);
});

test("the tags a project uses are suggested, the most used first", () => {
  const config = `export default defineProject({ tags: { team: "web" }, tests: { load: { tags: { team: "shop", env }, flows: [], thresholds: [{ tags: { region: "eu" }, metric: "p95Ms", limit: 1 }] } } });`;
  const text = `export default flow({ name: "Shop", tags: { team: "shop" } }, async (vu) => {
    await vu.transaction("Pay", async () => {
        await vu.post("/pay", { tags: { team: "a", region: vu.vars.region, step: \`pay-\${n}\` }, json: { tags: { color: "red" } }, extract: { tags: { jsonpath: "$.tags" } } });
        await vu.get("/x", { ...common, tags: { status: "x", ...more } });
    }, { tags: { region: "eu" } });
});`;
  const used = [...usedTags(config), ...usedTags(text)];
  assert.deepEqual(suggestedKeys(used, {}), ["team", "region", "env", "step"]);
  assert.deepEqual(suggestedKeys(used, { team: "x" }), ["region", "env", "step"]);
  assert.deepEqual(suggestedValues(used, "team"), ["shop", "a", "web"]);
  assert.deepEqual(suggestedValues(used, "region"), ["eu", "${vu.vars.region}"]);
  // A flow can't use a user's variables, and a local variable means nothing elsewhere.
  assert.deepEqual(suggestedValues(used, "region", true), ["eu"]);
  assert.deepEqual([suggestedValues(used, "step"), suggestedValues(used, "env"), suggestedValues(used, "new")], [[], [], []]);
});
