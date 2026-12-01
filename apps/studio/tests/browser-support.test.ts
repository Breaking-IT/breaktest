import assert from "node:assert/strict";
import test from "node:test";
import { endpointText, external, headedNote, headline, idle, KEPT, need, offersChromium, progress, reduce, sizes, usesBrowser, validationBrowser, type BrowserStatus, type SupportState } from "../src/lib/browser-support.ts";
import { mockBrowserSupport } from "../src/lib/mock-browser-support.ts";
import type { InstallEvent } from "../src/lib/backend.ts";

const status = (shell: boolean, chromium: boolean, node?: string): BrowserStatus => ({
  playwright: "1.58.2", ready: shell && !node, missing: shell ? null : "Chromium's headless shell is not installed: run `bt browser install`",
  missingHeaded: chromium ? null : "--headed needs full Chromium", root: "/u/.bt/browser", systemRoot: "/opt/breaktest/browser",
  package: { installed: true, version: "1.58.2", source: "bundled" }, node: node ? { error: node } : { version: "v24.11.1", source: "bundled" },
  headless: { installed: shell, sizeMb: 190 }, chromium: { installed: chromium, sizeMb: 330 },
});

test("a validation or run needs browser support only when it starts a browser flow", () => {
  const use = { flows: ["flows/shop.ts#default"], tests: ["load"] };
  assert.equal(usesBrowser(use, { validate: true, target: "flows/shop.ts#default" }), true);
  assert.equal(usesBrowser(use, { validate: true, target: "flows/api.ts#default" }), false);
  assert.equal(usesBrowser(use, { validate: true, target: "all-sequential" }), true);
  assert.equal(usesBrowser(use, { validate: true, target: "all-parallel" }), true);
  assert.equal(usesBrowser(use, { validate: false, test: "load" }), true);
  assert.equal(usesBrowser(use, { validate: false, test: "api-only" }), false);
  // No browser flow, or no engine to say: nothing is needed.
  assert.equal(usesBrowser(undefined, { validate: true, target: "all-sequential" }), false);
  assert.equal(usesBrowser({ flows: [], tests: [] }, { validate: true, target: "all-sequential" }), false);
});

test("the validation's browser options show for a target that drives a browser, or when that is not known", () => {
  // As the engine's check reports them: a flow that opens a page itself, one that does through a
  // helper module and one that runs a step of another flow's module are browser flows alike.
  const use = { flows: ["flows/shop.ts#default", "flows/helped.ts#default", "flows/chained.ts#default"], tests: ["smoke"] };
  for (const flow of use.flows) assert.equal(validationBrowser(use, flow), true, flow);
  assert.equal(validationBrowser(use, "flows/api.ts#default"), false, "an HTTP flow of a project with browser flows");
  assert.equal(validationBrowser(use, "all-sequential"), true);
  assert.equal(validationBrowser(use, "all-parallel"), true);
  // A project without a browser flow: the check's lists are empty.
  const none = { flows: [], tests: [] };
  assert.equal(validationBrowser(none, "flows/api.ts#default"), false);
  assert.equal(validationBrowser(none, "all-sequential"), false);
  assert.equal(validationBrowser(none, "all-parallel"), false);
  // Not known (no engine, or a configuration that did not resolve): better shown needlessly.
  assert.equal(validationBrowser(undefined, "flows/api.ts#default"), true);
  assert.equal(validationBrowser(null, "all-sequential"), true);
});

test("what is missing: support itself, only full Chromium for a headed run, or nothing", () => {
  assert.equal(need(status(false, false), false), "support");
  assert.equal(need(status(true, false), false), "none");
  assert.equal(need(status(true, false), true), "chromium");
  assert.equal(need(status(true, true), true), "none");
  // Without Node a run fails as well.
  assert.equal(need(status(true, true, "Node.js was not found on PATH: … set BT_NODE"), false), "support");
});

test("BT_BROWSER_ENDPOINT set to a value the engine refuses: not ready with everything installed, and no install is offered", () => {
  // As bt reports it: the variable decides, whatever is installed here.
  const refused: BrowserStatus = { ...status(true, true), ready: false, endpoint: { source: "BT_BROWSER_ENDPOINT", error: "a browser endpoint is ws://host:port/path, not http://invalid.example" } };
  assert.equal(external(refused), false);
  assert.equal(need(refused, false), "endpoint");
  assert.equal(need(refused, true), "endpoint");
  const state = reduce(idle(), { type: "status", status: refused, headed: false });
  assert.equal(state.phase, "missing");
  assert.equal(headline(state), "The browser servers of BT_BROWSER_ENDPOINT are not usable");
  assert.match(endpointText(refused), /not usable: a browser endpoint is/);
});

test("browser servers elsewhere (BT_BROWSER_ENDPOINT): nothing is missing, Show browser is said to have no effect", () => {
  // Nothing installed here, as bt reports it with servers configured.
  const elsewhere: BrowserStatus = { ...status(false, false, "no Node"), ready: true, endpoint: { source: "BT_BROWSER_ENDPOINT", count: 2 } };
  assert.equal(external(elsewhere), true);
  assert.equal(need(elsewhere, false), "none");
  assert.equal(need(elsewhere, true), "none", "a headed validation is not held back for full Chromium");
  assert.equal(offersChromium(elsewhere, true), false);
  assert.match(headedNote(elsewhere), /no effect/);
  assert.match(endpointText(elsewhere), /^2 servers from BT_BROWSER_ENDPOINT/);
  // The notice does not come up for it.
  assert.equal(reduce(idle(), { type: "status", status: elsewhere, headed: true, pending: { validate: true, test: null } }).phase, "idle");
  // A value that is no endpoint is what is wrong, not what is installed; the settings say why.
  const broken: BrowserStatus = { ...status(false, false), endpoint: { source: "BT_BROWSER_ENDPOINT", error: "expected a ws:// or wss:// URL" } };
  assert.equal(external(broken), false);
  assert.equal(need(broken, false), "endpoint");
  assert.equal(headedNote(broken), "");
  assert.match(endpointText(broken), /^not usable: /);
  assert.equal(headedNote(status(true, true)), "");
  assert.equal(endpointText(status(true, true)), "");
});

test("Show browser offers full Chromium when only the headless shell is installed", () => {
  assert.equal(offersChromium(status(true, false), true), true);
  assert.equal(offersChromium(status(true, false), false), false);
  assert.equal(offersChromium(status(true, true), true), false);
  // With nothing installed the validation's own start offers support instead.
  assert.equal(offersChromium(status(false, false), true), false);
  assert.equal(offersChromium(null, true), false);
});

test("missing, installing, then installed: the pending validation can start", () => {
  const pending = { validate: true, test: null };
  let state = reduce(idle(), { type: "status", status: status(false, false), headed: false, pending });
  assert.equal(state.phase, "missing");
  assert.equal(state.need, "support");
  assert.deepEqual(state.pending, pending);
  assert.equal(headline(state), "Browser support is not installed");
  assert.deepEqual(sizes(state.status), { headless: 190, chromium: 330 });
  state = reduce(state, { type: "install", choice: "headless" });
  assert.equal(state.phase, "installing");
  // A second start while one runs changes nothing.
  assert.equal(reduce(state, { type: "install", choice: "chromium" }).choice, "headless");
  // Dismissing does not hide a running install.
  assert.equal(reduce(state, { type: "dismiss" }).phase, "installing");
  state = reduce(state, { type: "line", line: "|■■■■      | 40% of 110 MiB" });
  assert.equal(progress(state.lines), 40);
  // A status during the install only updates what it shows.
  assert.equal(reduce(state, { type: "status", status: status(false, false), headed: false }).phase, "installing");
  state = reduce(state, { type: "done", ok: true, cancelled: false });
  assert.equal(state.phase, "installed");
  assert.deepEqual(state.pending, pending);
  // The fresh status after it keeps the notice with its button.
  state = reduce(state, { type: "status", status: status(true, false), headed: false });
  assert.equal(state.phase, "installed");
  assert.equal(reduce(state, { type: "dismiss" }).phase, "idle");
});

test("a failed install keeps bt's message and its output; a cancelled one can be started again", () => {
  let state: SupportState = reduce(reduce(idle(), { type: "status", status: status(false, false), headed: false }), { type: "install", choice: "chromium" });
  for (let i = 0; i < KEPT + 5; i++) state = reduce(state, { type: "line", line: `line ${i}` });
  assert.equal(state.lines.length, KEPT);
  assert.equal(state.lines.at(-1), `line ${KEPT + 4}`);
  const failed = reduce(state, { type: "done", ok: false, cancelled: false, error: "cannot download https://registry.npmjs.org/…: offline" });
  assert.equal(failed.phase, "failed");
  assert.match(failed.error!, /offline/);
  assert.equal(failed.choice, "chromium");
  const cancelled = reduce(state, { type: "done", ok: false, cancelled: true });
  assert.equal(cancelled.phase, "cancelled");
  assert.equal(reduce(cancelled, { type: "install", choice: "chromium" }).phase, "installing");
  // Lines and an end after the install are not taken.
  assert.equal(reduce(idle(), { type: "line", line: "late" }).lines.length, 0);
  assert.equal(reduce(idle(), { type: "done", ok: true, cancelled: false }).phase, "idle");
});

test("a status with everything a run needs shows no notice", () => {
  assert.equal(reduce(idle(), { type: "status", status: status(true, true), headed: true }).phase, "idle");
  assert.equal(reduce(idle(), { type: "status", status: status(true, false), headed: true }).need, "chromium");
});

test("progress follows Playwright's lines and starts over with each download", () => {
  assert.equal(progress([]), null);
  assert.equal(progress(["|■■   | 20% of 110 MiB", "|■■■■ | 80% of 110 MiB"]), 80);
  assert.equal(progress(["|■■■■ | 100% of 110 MiB", "  Chromium 145.0: downloading, about 330 MB on disk…"]), null);
});

/** Runs the preview's install to its end. */
async function install(scenario: string, headlessOnly: boolean): Promise<{ lines: string[]; done: InstallEvent }> {
  const mock = mockBrowserSupport(scenario);
  const lines: string[] = [];
  return new Promise((resolve) => {
    void mock.browserInstall(headlessOnly, (event) => { if (event.type === "line") lines.push(event.line); else resolve({ lines, done: event }); });
  });
}

test("the preview's install succeeds, or fails with what bt says", { timeout: 20_000 }, async () => {
  const mock = mockBrowserSupport("missing");
  assert.equal((await mock.browserStatus()).ready, false);
  const ok = await install("missing", true);
  assert.deepEqual(ok.done, { type: "done", ok: true, cancelled: false });
  assert.ok(ok.lines.some((line) => line.includes("Headless shell")));
  const offline = await install("offline", true);
  assert.equal(offline.done.type === "done" && offline.done.ok, false);
  assert.ok(offline.lines.some((line) => line.includes("ENOTFOUND")));
  const noNode = await install("no-node", true);
  assert.match(noNode.done.type === "done" ? noNode.done.error ?? "" : "", /BT_NODE/);
});
