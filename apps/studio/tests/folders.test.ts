import test from "node:test";
import assert from "node:assert/strict";
import { folderTree, inRunFolder, projectFolders, runFolderOptions, testOptions, folderKey, validFolder, NO_FOLDER } from "../src/lib/folders.ts";
import { createdIn, deleteFolder, flowDirectory, moveToFolder, renameFolder } from "../src/lib/folder-edit.ts";
import { createEntity, type Patch } from "../src/lib/project-entities.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import type { OutlineNode } from "../src/lib/backend.ts";

const flow = (name: string, imports = "") => `import { flow } from "breaktest";\n${imports}\nexport default flow({ name: "${name}" }, async (vu) => {\n});\n`;
const project = (): Record<string, string> => ({
  "": `import { defineProject } from "breaktest";
import login from "./flows/login";
import guest from "./flows/checkout-benchmark/guest";
import vat from "./flows/checkout-benchmark/eu/vat";

export default defineProject({
    profiles: {
        local: { default: true },
        staging: {
            folder: "Checkout benchmark",
            http: { baseUrl: "https://staging.example" },
        },
    },
    tests: {
        smoke: { duration: "1m", flows: [{ flow: login, loops: 1 }] },
        peak: {
            folder: "Checkout benchmark/Peak",
            duration: "1m",
            profile: "staging",
            flows: [
                { flow: guest, loops: 1 },
                { flow: vat, loops: 1 },
            ],
        },
    },
});
`,
  "flows/login.ts": flow("Login"),
  "flows/checkout-benchmark/guest.ts": flow("Guest", `import { pay } from "./pay";\nimport { common } from "../../shared/headers";`),
  "flows/checkout-benchmark/pay.ts": "export const pay = 1;\n",
  "flows/checkout-benchmark/eu/vat.ts": flow("VAT", `import { pay } from "../pay";`),
  "shared/headers.ts": `export const common = { accept: "*/*" };\n`,
});
/** The outline as a check gives it: flows are named by file and export. */
const outlineOf = (sources: Record<string, string>): OutlineNode[] => Object.entries(sources).flatMap(([file, text]) =>
  typescriptOutline(text, file || "breaktest.config.ts").outline.map(node => ({ ...node, file, detail: node.kind === "flow" ? `${file}#${node.detail}` : node.detail })));
function apply(sources: Record<string, string>, patches: Patch[]) {
  const out = { ...sources };
  for (const { file, before, after } of patches) {
    assert.equal(out[file] ?? null, before);
    if (after === null) delete out[file]; else out[file] = after;
  }
  return out;
}
const shape = (nodes: OutlineNode[]): unknown[] => nodes.map(node => node.kind === "projectFolder" ? [node.label, shape(node.children)] : node.label);
const section = (sources: Record<string, string>, kind: string, id: "tests" | "profiles" | "flows") => {
  const outline = outlineOf(sources);
  return shape(folderTree(outline.filter(node => node.kind === kind), id, outline));
};

test("a folder is one whatever its case and punctuation", () => {
  assert.equal(folderKey("Checkout benchmark/Jan. 2027"), "checkout-benchmark/jan-2027");
  assert.equal(folderKey("Prüfung"), "prüfung");
  for (const wrong of ["", " ", "/", "a/", "a//b", "a/../b"]) assert.equal(validFolder(wrong), false, wrong);
});

test("tests, profiles and flows show in the same folders, named as the configuration does", () => {
  const sources = project();
  assert.deepEqual(section(sources, "test", "tests"), [["Checkout benchmark", [["Peak", ["peak"]]]], "smoke"]);
  assert.deepEqual(section(sources, "profile", "profiles"), [["Checkout benchmark", ["staging"]], "local"]);
  assert.deepEqual(section(sources, "flow", "flows"), [["Checkout benchmark", [["eu", ["VAT"]], "Guest"]], "Login"]);
  assert.deepEqual(projectFolders(outlineOf(sources)).map(folder => folder.name), ["Checkout benchmark", "Checkout benchmark/eu", "Checkout benchmark/Peak"]);
  assert.deepEqual(testOptions(outlineOf(sources), ["peak", "smoke"]).map(option => [option.group, option.value]), [[undefined, "smoke"], ["Checkout benchmark / Peak", "peak"]]);
});

test("an empty folder shows only in the section it was made in", () => {
  const outline = outlineOf(project()), empty = [{ section: "tests" as const, folder: "Search" }];
  const tests = outline.filter(node => node.kind === "test");
  assert.deepEqual(shape(folderTree(tests, "tests", outline, empty)).at(1), ["Search", []]);
  assert.equal(JSON.stringify(shape(folderTree(outline.filter(node => node.kind === "flow"), "flows", outline, empty))).includes("Search"), false);
  const flat = tests.filter(node => node.label === "smoke");
  assert.equal(folderTree(flat, "tests", flat), flat);
});

test("items move into a folder and out of it again", () => {
  const sources = project();
  const into = apply(sources, moveToFolder(sources, [
    { kind: "test", label: "smoke" }, { kind: "profile", label: "local" }, { kind: "flow", label: "Login", file: "flows/login.ts" },
  ], "checkout benchmark"));
  assert.match(into[""], /smoke: \{ folder: "checkout benchmark", duration/);
  assert.match(into[""], /local: \{ folder: "checkout benchmark", default: true \}/);
  assert.match(into[""], /import login from "\.\/flows\/checkout-benchmark\/login";/);
  assert.equal(into["flows/login.ts"], undefined);
  const out = apply(into, moveToFolder(into, [
    { kind: "test", label: "smoke" }, { kind: "profile", label: "local" }, { kind: "flow", label: "Login", file: "flows/checkout-benchmark/login.ts" },
  ], ""));
  assert.deepEqual(out, sources);
  const guest = apply(sources, moveToFolder(sources, [{ kind: "flow", label: "Guest", file: "flows/checkout-benchmark/guest.ts" }], ""));
  assert.match(guest["flows/guest.ts"], /from "\.\/checkout-benchmark\/pay"/);
  assert.match(guest["flows/guest.ts"], /from "\.\.\/shared\/headers"/);
  assert.match(apply(sources, moveToFolder(sources, [{ kind: "test", label: "peak" }], ""))[""], /peak: \{\n {12}duration/);
  assert.throws(() => moveToFolder(sources, [{ kind: "flow", label: "X", file: "" }], "a"), /is written in breaktest\.config\.ts/);
  assert.throws(() => moveToFolder({ ...sources, "flows/guest.ts": "" }, [{ kind: "flow", label: "Guest", file: "flows/checkout-benchmark/guest.ts" }], ""), /already exists/);
});

test("renaming a folder takes its tests, profiles, flows and modules along", () => {
  const sources = project();
  const next = apply(sources, renameFolder(sources, "Checkout benchmark", "Archive/Checkout"));
  assert.match(next[""], /folder: "Archive\/Checkout",/);
  assert.match(next[""], /folder: "Archive\/Checkout\/Peak",/);
  assert.match(next[""], /"\.\/flows\/archive\/checkout\/eu\/vat"/);
  assert.match(next["flows/archive/checkout/eu/vat.ts"], /from "\.\.\/pay"/);
  assert.match(next["flows/archive/checkout/guest.ts"], /from "\.\.\/\.\.\/\.\.\/shared\/headers"/);
  assert.equal(Object.keys(next).some(file => file.includes("checkout-benchmark")), false);
  // Another spelling of the same folder leaves the files where they are.
  assert.deepEqual(renameFolder(sources, "Checkout benchmark", "Checkout Benchmark").map(patch => patch.file), [""]);
  assert.throws(() => renameFolder(sources, "Checkout benchmark", "Checkout benchmark/Old"), /into itself/);
  assert.throws(() => renameFolder(sources, "Checkout benchmark", " / "), /needs a name/);
});

test("deleting a folder removes what is in it and names what is outside", () => {
  const sources = project();
  const gone = deleteFolder(sources, "Checkout benchmark");
  assert.deepEqual([gone.tests, gone.profiles, gone.flows.sort()], [["peak"], ["staging"], ["Guest", "VAT"]]);
  const next = apply(sources, gone.patches);
  assert.deepEqual(Object.keys(next).sort(), ["", "flows/login.ts", "shared/headers.ts"]);
  assert.equal(/checkout|staging|peak/i.test(next[""]), false);
  assert.match(next[""], /smoke/);

  const shared = project();
  shared[""] = shared[""].replace("{ flow: login, loops: 1 }", "{ flow: login, loops: 1 }, { flow: guest, loops: 1 }");
  const outside = deleteFolder(shared, "checkout-benchmark");
  assert.deepEqual([outside.updatedTests, outside.removedTests], [["smoke"], []]);

  const profile = project();
  profile[""] = profile[""].replace(`smoke: { duration`, `smoke: { profile: "staging", duration`);
  assert.throws(() => deleteFolder(profile, "Checkout benchmark"), /Profile staging is used outside the folder/);
  const helper = { ...project(), "flows/login.ts": flow("Login", `import { pay } from "./checkout-benchmark/pay";`) };
  assert.throws(() => deleteFolder(helper, "Checkout benchmark"), /pay\.ts is used outside the folder, at flows\/login\.ts:2/);
});

test("a new item can start in a folder", () => {
  const sources = project(), outline = outlineOf(sources);
  const added = createdIn(createEntity(sources, outline, "tests", "baseline"), "test", "baseline", "Checkout benchmark");
  assert.match(added[0].after!, /baseline: \{\n {12}folder: "Checkout benchmark",\n {12}duration/);
  assert.match(createdIn(createEntity(sources, outline, "profiles", "p"), "profile", "p", "A")[0].after!, /p: \{ folder: "A" \}/);
  const directory = flowDirectory(Object.keys(sources), "Checkout Benchmark/New one");
  assert.equal(directory, "flows/checkout-benchmark/new-one");
  const [module] = createEntity(sources, outline, "flows", "Pay later", undefined, directory);
  assert.equal(module.file, "flows/checkout-benchmark/new-one/pay-later.ts");
});

test("runs are found by the folder of their test, also once the test is gone", () => {
  const folders = { smoke: "", peak: "Checkout/Peak" };
  const runs = [{ test: "smoke", folder: "Old" }, { test: "peak" }, { test: "deleted", folder: "checkout" }, { test: "unknown" }];
  const chosen = (key: string) => runs.filter(run => inRunFolder(run, key, folders)).map(run => run.test);
  assert.deepEqual(chosen("checkout"), ["peak", "deleted"]);
  assert.deepEqual(chosen("checkout/peak"), ["peak"]);
  assert.deepEqual(chosen(NO_FOLDER), ["smoke", "unknown"]);
  assert.deepEqual(chosen("").length, 4);
  assert.deepEqual(runFolderOptions(runs, folders).map(option => option.label), ["All folders (4)", "Checkout (2)", "Checkout / Peak (1)", "Not in a folder (2)"]);
  assert.deepEqual(runFolderOptions([{ test: "smoke" }], { smoke: "" }), []);
});
