import { test } from "node:test";
import assert from "node:assert/strict";
import { flagKeys, flagMarks, stepFlag, explorerOrder, newFlag, elementKinds, type FlagSet } from "../src/lib/plan-flags.ts";

const node = (kind: string, path: string[], label: string, file?: string, children: any[] = []) => ({ kind, path, label, detail: "", line: 1, children, ...(file ? { file } : {}) });
// A project: a config with a test and a profile, two flow files and a file with a shared header set.
const nodes = [
  node("test", ["tests", "load"], "load", undefined, [node("workload", ["tests", "load", "flows", "0"], "browse")]),
  node("flow", [], "Browse", "flows/browse.ts", [
    node("request", ["@ts", "0", "request"], "Homepage", "flows/browse.ts"),
    node("transaction", ["@ts", "1", "transaction"], "Checkout", "flows/browse.ts", [node("request", ["@ts", "1", "transaction", "steps", "0", "request"], "Pay", "flows/browse.ts")]),
  ]),
  node("flow", [], "Admin", "flows/admin.ts", [node("request", ["@ts", "0", "request"], "Users", "flows/admin.ts")]),
  node("headerProfile", [], "client", "shared/headers.ts"),
  node("profile", ["profiles", "local"], "local"),
];
const set = (change: Partial<FlagSet>): FlagSet => ({ ...newFlag([]), ...change });
const key = (file: string, path: string) => (file ? `${file}:` : "") + path;

test("a flag on names matches element labels across files, in explorer order", () => {
  assert.deepEqual(flagKeys(set({ query: "pay|home", regex: true }), nodes), [key("flows/browse.ts", "@ts/0/request"), key("flows/browse.ts", "@ts/1/transaction/steps/0/request")]);
  assert.deepEqual(flagKeys(set({ query: "PAY", caseSensitive: true }), nodes), []);
  assert.deepEqual(flagKeys(set({ query: "" }), nodes), []);
  assert.throws(() => flagKeys(set({ query: "(", regex: true }), nodes));
});

test("a whole-word flag matches names where no letter, digit or _ stands next to it", () => {
  assert.deepEqual(flagKeys(set({ query: "pay", wholeWord: true }), nodes), [key("flows/browse.ts", "@ts/1/transaction/steps/0/request")]);
  assert.deepEqual(flagKeys(set({ query: "pa", wholeWord: true }), nodes), [], "part of a word is no whole word");
  assert.deepEqual(flagKeys(set({ query: "home", wholeWord: true }), nodes), [], "Homepage has home only as part of a word");
  assert.deepEqual(flagKeys(set({ query: "homepage", wholeWord: true }), nodes), [key("flows/browse.ts", "@ts/0/request")]);
});

test("a flag on element types and the colour of a new flag", () => {
  assert.deepEqual(flagKeys(set({ query: "transaction, headerProfile", mode: "types" }), nodes), [key("flows/browse.ts", "@ts/1/transaction"), key("shared/headers.ts", "")]);
  const first = newFlag([]);
  const second = newFlag([first]);
  assert.notEqual(first.color, second.color);
  assert.equal(second.id, first.id + 1);
});

test("marks show a flag's colour on the element and a subtle mark on every element around it", () => {
  const pay = key("flows/browse.ts", "@ts/1/transaction/steps/0/request");
  const marks = flagMarks(nodes, [{ color: "red", keys: [pay] }, { color: "blue", keys: [key("flows/browse.ts", "@ts/1/transaction")] }]);
  assert.deepEqual(marks[pay], { colors: ["red"], inside: [] });
  assert.deepEqual(marks[key("flows/browse.ts", "@ts/1/transaction")], { colors: ["blue"], inside: ["red"] });
  assert.deepEqual(marks[key("flows/browse.ts", "")], { colors: [], inside: ["blue", "red"] });
  assert.equal(marks[key("flows/admin.ts", "")], undefined);
});

test("next and previous go round the flagged elements from the selection", () => {
  const order = explorerOrder(nodes);
  const flagged = [key("flows/browse.ts", "@ts/0/request"), key("flows/admin.ts", "@ts/0/request")];
  assert.equal(stepFlag(order, flagged, null, 1), flagged[0]);
  assert.equal(stepFlag(order, flagged, null, -1), flagged[1]);
  assert.equal(stepFlag(order, flagged, flagged[0], 1), flagged[1]);
  assert.equal(stepFlag(order, flagged, flagged[1], 1), flagged[0]);
  assert.equal(stepFlag(order, flagged, flagged[0], -1), flagged[1]);
  // From an element that is not flagged: the first flagged one after or before it.
  assert.equal(stepFlag(order, flagged, key("flows/browse.ts", "@ts/1/transaction"), 1), flagged[1]);
  assert.equal(stepFlag(order, flagged, key("flows/browse.ts", "@ts/1/transaction"), -1), flagged[0]);
  assert.equal(stepFlag(order, [], null, 1), null);
});

test("the flag panel's kinds come from one pass over the outline", () => {
  assert.deepEqual(elementKinds(nodes), ["flow", "headerProfile", "profile", "request", "test", "transaction", "workload"]);
  const big = [node("flow", ["flows", "f"], "F", undefined, Array.from({ length: 5000 }, (_, i) => node(i % 2 ? "request" : "think", ["flows", "f", "steps", String(i), "request"], `R${i}`)))];
  const start = performance.now();
  assert.deepEqual(elementKinds(big), ["flow", "request", "think"]);
  assert.ok(performance.now() - start < 100);
});
