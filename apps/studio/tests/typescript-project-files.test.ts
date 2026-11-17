// Forms of a project of several files: a config that imports flows from modules of their own.
// The outline is the one Studio shows (typescript-backend.ts), so flows are named `file#export`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { parse, stringify } from "yaml";
import { withTypeScript } from "../src/lib/typescript-backend.ts";
import { applyForm, formModel, projectFlows, testFlowChoices, type FormProject } from "../src/lib/typescript-forms.ts";
import type { OutlineNode, Transport } from "../src/lib/backend.ts";

const config = `import { defineProject } from "breaktest";
import checkout from "./flows/checkout";
import { search } from "./flows/catalog";

export default defineProject({
    profiles: {
        acc: {
            default: true,
            http: { baseUrl: "https://acc.example", responseTimeout: "30s" },
            headers: { "x-env": "acc" },
            variables: { user: "demo" },
        },
        prod: { http: { baseUrl: "https://prod.example" } },
    },
    tests: {
        load: {
            duration: "10m",
            flows: [
                { flow: checkout, loops: 1 },
                { flow: search, name: "Searching", loops: 2 },
            ],
        },
    },
});
`;
const checkout = `import { flow } from "breaktest";
export default flow({ name: "Checkout" }, async (vu) => {
    await vu.get("/cart");
});
`;
// Several flows in one module, as named exports.
const catalog = `import { flow } from "breaktest";
export const search = flow({ name: "Search" }, async (vu) => { await vu.get("/search"); });
export const browse = flow({ name: "Browse", profile: "prod" }, async (vu) => { await vu.get("/"); });
`;
const home = `import { flow } from "breaktest";
export default flow({ name: "Home" }, async (vu) => { await vu.get("/home"); });
`;

async function project(files: Record<string, string>) {
  const api = withTypeScript({ readFile: async (path: string) => { if (!(path in files)) throw new Error(`missing ${path}`); return files[path]; } } as unknown as Transport);
  const checked = await api.check("/p/breaktest.config.ts", {});
  assert.deepEqual(checked.diagnostics.filter((d) => d.severity === "error"), []);
  return checked.outline;
}
const files = () => ({ "/p/breaktest.config.ts": config, "/p/flows/checkout.ts": checkout, "/p/flows/catalog.ts": catalog, "/p/flows/home.ts": home });
const find = (outline: OutlineNode[], kind: string, label: string) => outline.find((n) => n.kind === kind && n.label === label)!;

test("a flow in a module of its own sees the profiles of the config, with their settings", async () => {
  const outline = await project(files());
  const browse = find(outline, "flow", "Browse");
  assert.equal(browse.file, "flows/catalog.ts");
  // Without the config the module has no profiles: what the flow screen showed before.
  assert.equal(formModel(catalog, browse)!.plan, "");
  const model = formModel(catalog, browse, { config })!;
  const profiles = parse(model.plan!).profiles;
  assert.deepEqual(Object.keys(profiles), ["acc", "prod"]);
  assert.equal(profiles.acc.default, true);
  // The values a flow's overrides show grey.
  assert.deepEqual(profiles.acc.http, { baseUrl: "https://acc.example", responseTimeout: "30s" });
  assert.deepEqual(profiles.acc.headers, { "x-env": "acc" });
  assert.deepEqual(profiles.acc.variables, { user: "demo" });
  // Unsaved edits of the config are what the form reads.
  const edited = config.replace('default: true,\n', "").replace("prod: { http", "prod: { default: true, http");
  assert.equal(parse(formModel(catalog, browse, { config: edited })!.plan!).profiles.prod.default, true);
});

test("test entries resolve to the imported flows, by default and named export", async () => {
  const outline = await project(files());
  const flows = projectFlows(outline);
  assert.deepEqual(flows.map((f) => [f.file, f.exportName, f.name]), [["flows/checkout.ts", "default", "Checkout"], ["flows/catalog.ts", "search", "Search"], ["flows/catalog.ts", "browse", "Browse"]]);
  // The explorer names a flow by its file and export, which no entry of a test writes: the
  // test screen used to offer those ids, so every entry showed as "(missing)".
  assert.equal(find(outline, "flow", "Checkout").detail, "flows/checkout.ts#default");
  const choices = testFlowChoices(config, flows);
  assert.deepEqual(choices, [{ id: "checkout", name: "Checkout" }, { id: "search", name: "Search" }, { id: "flows/catalog.ts#browse", name: "Browse" }]);
  // The entries hold the names the config imports: each is one of the choices, not "(missing)".
  const load = find(outline, "test", "load");
  const entries = parse(formModel(config, load, { config, flows })!.yaml).tests.load.flows;
  assert.deepEqual(entries.map((e: { flow: string }) => e.flow), ["checkout", "search"]);
  for (const entry of entries) assert.ok(choices.some((c) => c.id === entry.flow), entry.flow);
});

/** A form edit of the test: change its plan data and write it back. */
function editTest(text: string, outline: OutlineNode[], context: FormProject, change: (t: any) => void): string {
  const node = find(outline, "test", "load"), model = formModel(text, node, context)!, plan = parse(model.yaml);
  change(plan.tests.load);
  return applyForm(text, text, node, stringify(plan), context);
}

test("adding a flow the config does not import yet adds the import and uses its name", async () => {
  const all = files();
  const outline = await project(all);
  const context = { config, flows: projectFlows(outline) };
  // A second named export of a module the config imports from: added to that import.
  const named = editTest(config, outline, context, (t) => t.flows.push({ flow: "flows/catalog.ts#browse", loops: 1 }));
  assert.equal(named, config.replace('import { search } from "./flows/catalog";', 'import { search, browse } from "./flows/catalog";')
    .replace('{ flow: search, name: "Searching", loops: 2 },\n', '{ flow: search, name: "Searching", loops: 2 },\n                { flow: browse, loops: 1 },\n'));
  // The new config resolves the flow by that name now.
  assert.ok(testFlowChoices(named, context.flows).some((c) => c.id === "browse"));

  // A module the config does not import: a new import line after the last one.
  const withHome = { ...all, "/p/breaktest.config.ts": config.replace('import { search } from "./flows/catalog";', 'import { search } from "./flows/catalog";\nimport "./flows/home";') };
  const homeOutline = await project(withHome);
  const homeContext = { config: withHome["/p/breaktest.config.ts"], flows: projectFlows(homeOutline) };
  assert.ok(homeContext.flows.some((f) => f.file === "flows/home.ts"));
  const added = editTest(homeContext.config, homeOutline, homeContext, (t) => t.flows.push({ flow: "flows/home.ts#default", loops: 1 }));
  assert.match(added, /import "\.\/flows\/home";\nimport home from "\.\/flows\/home";\n/);
  assert.match(added, /\{ flow: home, loops: 1 \}/);
  // A name the config already uses is not taken twice.
  const clash = homeContext.config.replace('import { defineProject } from "breaktest";', 'import { defineProject } from "breaktest";\nconst home = 1;');
  const clashed = editTest(clash, await project({ ...withHome, "/p/breaktest.config.ts": clash }), { config: clash, flows: homeContext.flows }, (t) => t.flows.push({ flow: "flows/home.ts#default" }));
  assert.match(clashed, /import home2 from "\.\/flows\/home";/);
  assert.match(clashed, /\{ flow: home2 \}/);
  // Two entries of one new flow import it once.
  const twice = editTest(homeContext.config, homeOutline, homeContext, (t) => t.flows.push({ flow: "flows/home.ts#default" }, { flow: "flows/home.ts#default", loops: 3 }));
  assert.equal(twice.match(/import home from/g)?.length, 1);
  // Switching an existing entry to another flow of a module already imported needs no import.
  const swapped = editTest(config, outline, context, (t) => { t.flows[0].flow = "search"; });
  assert.equal(swapped, config.replace("{ flow: checkout, loops: 1 }", "{ flow: search, loops: 1 }"));
});

test("+ Add flow on the test screen writes the import and the entry", async () => {
  const { addEntry } = await import("../src/lib/load-model.ts");
  const outline = await project(files());
  const flows = projectFlows(outline), node = find(outline, "test", "load"), model = formModel(config, node, { config, flows })!;
  const id = testFlowChoices(config, flows).find((c) => c.name === "Browse")!.id;
  const edited = addEntry(model.yaml, model.path, id, "Browse").text;
  // Before, the form wrote the explorer's id and the edit was refused.
  assert.throws(() => applyForm(config, config, node, edited), /cannot be written as the flow of a test/);
  const next = applyForm(config, config, node, edited, { config, flows });
  assert.match(next, /import \{ search, browse \} from "\.\/flows\/catalog";/);
  assert.match(next, /\{ flow: browse \}/);
});

test("a new entry keeps the layout of the entries before it", async () => {
  const twoSpaces = `import { defineProject } from "breaktest";\nimport checkout from "./flows/checkout";\nimport { search } from "./flows/catalog";\n\nexport default defineProject({\n  tests: {\n    load: {\n      duration: "1m",\n      flows: [\n        {\n          flow: checkout,\n          loops: 1,\n        },\n      ],\n    },\n  },\n});\n`;
  const outline = await project({ ...files(), "/p/breaktest.config.ts": twoSpaces });
  const next = editTest(twoSpaces, outline, { config: twoSpaces, flows: projectFlows(outline) }, (t) => t.flows.push({ flow: "search", loops: 2 }));
  assert.equal(next, twoSpaces.replace("          loops: 1,\n        },\n", "          loops: 1,\n        },\n        { flow: search, loops: 2 },\n"));
});
