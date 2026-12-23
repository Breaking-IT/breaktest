import test from "node:test";
import assert from "node:assert/strict";
import { carryProjectSettings, copyName, isProjectPlan, overPackLimit, parentFolder, resultsLabel, resultsSummary, savedAsNotes, sizeLabel, unsavedBuffers } from "../src/lib/save-as.ts";
import { menuDispatcher } from "../src/lib/app-menu.ts";

test("a project has a folder to save as, a plan in one file does not", () => {
  assert.ok(isProjectPlan("/work/shop/breaktest.config.ts") && isProjectPlan("C:\\work\\shop\\breaktest.config.js"));
  assert.ok(isProjectPlan("breaktest.config.mts"));
  assert.ok(!isProjectPlan("/work/shop/untitled.ts") && !isProjectPlan("/work/breaktest.config.ts/plan.ts"));
  assert.ok(!isProjectPlan("/work/my-breaktest.config.ts"));
});

test("the unsaved text that goes into the copy: the file in the editor and the files that left it changed", () => {
  const others = {
    "/p/flows/a.ts": { text: "a edited", saved: "a" },
    "/p/flows/b.ts": { text: "b", saved: "b" },
  };
  assert.deepEqual(unsavedBuffers("/p/breaktest.config.ts", "config edited", "config", others), {
    "/p/flows/a.ts": "a edited",
    "/p/breaktest.config.ts": "config edited",
  });
  // Nothing unsaved: the copy is the files on disk.
  assert.deepEqual(unsavedBuffers("/p/breaktest.config.ts", "config", "config", { "/p/flows/b.ts": others["/p/flows/b.ts"] }), {});
  // The file in the editor is what the editor has, whatever was kept of it earlier.
  assert.deepEqual(unsavedBuffers("/p/flows/a.ts", "a", "a", others), {});
  assert.deepEqual(unsavedBuffers(null, "", "", others), { "/p/flows/a.ts": "a edited" });
});

test("the saved runs are counted, with their size when every run has one", () => {
  assert.deepEqual(resultsSummary([]), { runs: 0, bytes: 0 });
  assert.deepEqual(resultsSummary([{ sizeBytes: 1_500_000 }, { sizeBytes: 500_000 }]), { runs: 2, bytes: 2_000_000 });
  assert.deepEqual(resultsSummary([{ sizeBytes: 10 }, {}]), { runs: 2, bytes: null });
  assert.equal(resultsLabel({ runs: 0, bytes: 0 }), "");
  assert.equal(resultsLabel({ runs: 1, bytes: 2048 }), "1 saved run, 2 KB");
  assert.equal(resultsLabel({ runs: 1200, bytes: 13_002_342 }), "1,200 saved runs, 12.4 MB");
  assert.equal(resultsLabel({ runs: 3, bytes: null }), "3 saved runs");
});

test("sizes read as a person writes them", () => {
  assert.equal(sizeLabel(0), "1 KB");
  assert.equal(sizeLabel(900), "1 KB");
  assert.equal(sizeLabel(940 * 1024), "940 KB");
  assert.equal(sizeLabel(1024 * 1024), "1.0 MB");
  assert.equal(sizeLabel(340 * 1024 ** 2), "340 MB");
  assert.equal(sizeLabel(3.2 * 1024 ** 3), "3.2 GB");
});

test("runs larger than a pack holds are told before packing", () => {
  assert.ok(!overPackLimit({ runs: 2, bytes: 1024 ** 3 }));
  assert.ok(overPackLimit({ runs: 2, bytes: 2 * 1024 ** 3 }));
  assert.ok(!overPackLimit({ runs: 2, bytes: null }));
});

test("the folder a path is in", () => {
  assert.equal(parentFolder("/work/shop"), "/work");
  assert.equal(parentFolder("C:\\work\\shop"), "C:\\work");
  // A bare name is in no folder; a folder directly in the root is in the root.
  assert.equal(parentFolder("shop"), "");
  assert.equal(parentFolder("/shop"), "/");
  assert.equal(parentFolder("C:\\shop"), "C:\\");
});

test("Save As proposes the project's folder name with -copy, beside the project", () => {
  assert.equal(copyName("/work/shop"), "shop-copy");
  assert.equal(copyName("C:\\work\\Shop tests\\"), "Shop tests-copy");
  assert.equal(copyName(""), "project-copy");
  // The proposal is a sibling of the project: its location is the folder the project is in.
  assert.equal(`${parentFolder("/work/shop")}/${copyName("/work/shop")}`, "/work/shop-copy");
});

function storage(entries: Record<string, string>) {
  const values = new Map(Object.entries(entries));
  return {
    values,
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
    removeItem: (key: string) => void values.delete(key),
    key: (index: number) => [...values.keys()][index] ?? null,
    get length() { return values.size; },
  };
}

test("what Studio remembers of a project goes with it to the new folder", () => {
  const from = "/work/shop/breaktest.config.ts", to = "/backup/shop/breaktest.config.ts";
  const runs = (project: string, name: string) => "bt-threshold-runs:" + JSON.stringify([project, name]);
  const store = storage({
    ["bt-run-setup:" + from]: "[setups]",
    ["bt-validation-target:" + from]: "flows/main.ts#default",
    ["bt-validation-profile:" + from]: "staging",
    [runs(from, "smoke")]: "[smoke runs]",
    [runs(from, "stress")]: "[stress runs]",
    // Left by a project that was at the new place before.
    ["bt-ignored-problems:" + to]: "[stale]",
    [runs(to, "old")]: "[stale runs]",
    // Another project's, and settings that are not per project.
    ["bt-run-setup:/work/other/breaktest.config.ts"]: "[other]",
    [runs("/work/other/breaktest.config.ts", "smoke")]: "[other runs]",
    "bt-theme": "dark",
    "bt-threshold-runs:not json": "x",
  });
  const before = new Map(store.values);
  carryProjectSettings(store, from, to);
  assert.equal(store.getItem("bt-run-setup:" + to), "[setups]");
  assert.equal(store.getItem("bt-validation-target:" + to), "flows/main.ts#default");
  assert.equal(store.getItem("bt-validation-profile:" + to), "staging");
  assert.equal(store.getItem(runs(to, "smoke")), "[smoke runs]");
  assert.equal(store.getItem(runs(to, "stress")), "[stress runs]");
  // The project had no ignored problems: what the place remembered is gone.
  assert.equal(store.getItem("bt-ignored-problems:" + to), null);
  assert.equal(store.getItem(runs(to, "old")), null);
  // The project it was saved from, and everything else, is as it was.
  for (const [key, value] of before) if (!key.includes(to)) assert.equal(store.getItem(key), value, key);
  // Saving over itself changes nothing.
  const same = new Map(store.values);
  carryProjectSettings(store, to, to);
  assert.deepEqual(store.values, same);
});

test("a Save As tells what it left out, and nothing when all went along", () => {
  const saved = { config: "/b/breaktest.config.ts", files: 12, bytes: 4096, runs: 3, runsLeftOut: [] as string[], notes: [] as string[] };
  assert.deepEqual(savedAsNotes(saved, true), []);
  assert.deepEqual(savedAsNotes({ ...saved, runs: 0 }, false), []);
  assert.deepEqual(savedAsNotes({ ...saved, runsLeftOut: ["run-9"] }, true), ["3 saved runs copied.", "A run the engine was still writing was left out: run-9."]);
  assert.deepEqual(savedAsNotes({ ...saved, runs: 1, runsLeftOut: ["a", "b"], notes: ["The link data/x was not copied: denied"] }, true), ["1 saved run copied.", "2 runs the engine was still writing were left out: a, b.", "The link data/x was not copied: denied"]);
  assert.deepEqual(savedAsNotes({ ...saved, notes: ["Editor support was not set up"] }, false), ["Editor support was not set up"]);
});

test("Save As runs once when the menu and its shortcut both deliver the key", () => {
  let now = 0, ran = 0;
  const run = menuDispatcher({ "save-as": () => ran++ }, () => now);
  assert.ok(run("save-as", "keyboard"));
  now = 50;
  assert.ok(!run("save-as", "menu"));
  now = 1000;
  assert.ok(run("save-as", "menu"));
  assert.equal(ran, 2);
});
