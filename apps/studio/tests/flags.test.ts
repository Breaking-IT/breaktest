import { test } from "node:test";
import assert from "node:assert/strict";
import { flagKeys, flagMarks, stepFlag, explorerOrder, newFlag, elementKinds, type FlagSet } from "../src/lib/plan-flags.ts";
import { searchFiles, groupHits, hitLine, hitFileLine, replaceInFiles, type SearchOptions } from "../src/lib/search-plan.ts";

const node = (kind: string, path: string[], label: string, file?: string, children: any[] = []) => ({ kind, path, label, detail: "", line: 1, children, ...(file ? { file } : {}) });
// A project: a manifest with a test and a profile, two flow files and a shared header set file.
const nodes = [
  node("test", ["tests", "load"], "load", undefined, [node("workload", ["tests", "load", "flows", "0"], "browse")]),
  node("flow", [], "Browse", "flows/browse.yaml", [
    node("request", ["steps", "0", "request"], "Homepage", "flows/browse.yaml"),
    node("transaction", ["steps", "1", "transaction"], "Checkout", "flows/browse.yaml", [node("request", ["steps", "1", "transaction", "steps", "0", "request"], "Pay", "flows/browse.yaml")]),
  ]),
  node("flow", [], "Admin", "flows/admin.yaml", [node("request", ["steps", "0", "request"], "Users", "flows/admin.yaml")]),
  node("headerProfile", [], "client", "shared/headers/client.yaml"),
  node("profile", ["profiles", "local"], "local"),
];
const files = [
  { file: "", text: "tests:\n  load:\n    duration: 1m\n    flows:\n      - flow: browse\nprofiles:\n  local:\n    http: {baseUrl: http://localhost}\n" },
  { file: "flows/browse.yaml", text: "name: Browse\nsteps:\n  - request: {name: Homepage, path: /api/home}\n  - transaction:\n      name: Checkout\n      steps:\n        - request:\n            name: Pay\n            path: /api/pay\n            headers: {X-Api-Key: secret}\n            body:\n              text: |\n                first line\n                pay with api key\n" },
  { file: "flows/admin.yaml", text: "name: Admin\nsteps:\n  - request: {name: Users, path: /admin/users}\n" },
  { file: "shared/headers/client.yaml", text: "X-Api-Key: abc\nAccept: application/json\n" },
];
const set = (change: Partial<FlagSet>): FlagSet => ({ ...newFlag([]), ...change });
const key = (file: string, path: string) => (file ? `${file}:` : "") + path;

test("a flag on names matches element labels across files, in explorer order", () => {
  assert.deepEqual(flagKeys(set({ query: "pay|home", regex: true }), nodes), [key("flows/browse.yaml", "steps/0/request"), key("flows/browse.yaml", "steps/1/transaction/steps/0/request")]);
  assert.deepEqual(flagKeys(set({ query: "PAY", caseSensitive: true }), nodes), []);
  assert.deepEqual(flagKeys(set({ query: "" }), nodes), []);
  assert.throws(() => flagKeys(set({ query: "(", regex: true }), nodes));
});

test("a flag on any field finds the element that holds the text, a header set's header names included", () => {
  const found = flagKeys(set({ query: "x-api-key", mode: "fields" }), nodes, files);
  assert.deepEqual(found, [key("flows/browse.yaml", "steps/1/transaction/steps/0/request"), key("shared/headers/client.yaml", "")]);
  const word = flagKeys(set({ query: "api", mode: "fields", wholeWord: true }), nodes, files);
  assert.ok(word.includes(key("flows/browse.yaml", "steps/0/request")), "/api/home has api as a word");
  assert.ok(word.includes(key("shared/headers/client.yaml", "")), "X-Api-Key: the dashes make Api a word");
  assert.ok(!flagKeys(set({ query: "ap", mode: "fields", wholeWord: true }), nodes, files).length, "part of a word is no whole word");
});

test("a flag on element types and the colour of a new flag", () => {
  assert.deepEqual(flagKeys(set({ query: "transaction, headerProfile", mode: "types" }), nodes), [key("flows/browse.yaml", "steps/1/transaction"), key("shared/headers/client.yaml", "")]);
  const first = newFlag([]);
  const second = newFlag([first]);
  assert.notEqual(first.color, second.color);
  assert.equal(second.id, first.id + 1);
});

test("marks show a flag's colour on the element and a subtle mark on every element around it", () => {
  const pay = key("flows/browse.yaml", "steps/1/transaction/steps/0/request");
  const marks = flagMarks(nodes, [{ color: "red", keys: [pay] }, { color: "blue", keys: [key("flows/browse.yaml", "steps/1/transaction")] }]);
  assert.deepEqual(marks[pay], { colors: ["red"], inside: [] });
  assert.deepEqual(marks[key("flows/browse.yaml", "steps/1/transaction")], { colors: ["blue"], inside: ["red"] });
  assert.deepEqual(marks[key("flows/browse.yaml", "")], { colors: [], inside: ["blue", "red"] });
  assert.equal(marks[key("flows/admin.yaml", "")], undefined);
});

test("next and previous go round the flagged elements from the selection", () => {
  const order = explorerOrder(nodes);
  const flagged = [key("flows/browse.yaml", "steps/0/request"), key("flows/admin.yaml", "steps/0/request")];
  assert.equal(stepFlag(order, flagged, null, 1), flagged[0]);
  assert.equal(stepFlag(order, flagged, null, -1), flagged[1]);
  assert.equal(stepFlag(order, flagged, flagged[0], 1), flagged[1]);
  assert.equal(stepFlag(order, flagged, flagged[1], 1), flagged[0]);
  assert.equal(stepFlag(order, flagged, flagged[0], -1), flagged[1]);
  // From an element that is not flagged: the first flagged one after or before it.
  assert.equal(stepFlag(order, flagged, key("flows/browse.yaml", "steps/1/transaction"), 1), flagged[1]);
  assert.equal(stepFlag(order, flagged, key("flows/browse.yaml", "steps/1/transaction"), -1), flagged[0]);
  assert.equal(stepFlag(order, [], null, 1), null);
});

const options: SearchOptions = { query: "x-api-key", regex: false, caseSensitive: false, scope: [], areas: [], rowField: "both", types: [], byType: false };

test("project search treats a shared header set file's keys as header names", () => {
  const { hits, errors } = searchFiles(files, nodes, { ...options, areas: ["headers"], rowField: "names" });
  assert.deepEqual(errors, []);
  assert.deepEqual(hits.map((h) => [h.file, h.path, h.key, h.area]), [
    ["flows/browse.yaml", ["steps", "1", "transaction", "steps", "0", "request", "headers", "X-Api-Key"], true, "headers"],
    ["shared/headers/client.yaml", ["X-Api-Key"], true, "headers"],
  ]);
  assert.equal(searchFiles(files, nodes, { ...options, areas: ["headers"], rowField: "values" }).hits.length, 0);
  // Its values are header values too, never names or URLs.
  const values = searchFiles(files, nodes, { ...options, query: "application/json" }).hits;
  assert.deepEqual(values.map((h) => [h.area, h.key, h.row]), [["headers", false, ["Accept"]]]);
});

test("renaming a header in a header set file and in a flow file, all or nothing", () => {
  const { hits } = searchFiles(files, nodes, { ...options, rowField: "names" });
  const changed = replaceInFiles(files, hits, options, "X-Client-Key");
  assert.deepEqual(Object.keys(changed).sort(), ["flows/browse.yaml", "shared/headers/client.yaml"]);
  assert.match(changed["shared/headers/client.yaml"], /^X-Client-Key: abc\nAccept: application\/json\n$/);
  assert.match(changed["flows/browse.yaml"], /X-Client-Key: secret/);
  // A rename that collides with another header fails, and nothing is returned.
  assert.throws(() => replaceInFiles(files, hits, options, "accept"), /duplicate/);
});

test("scope limits the search to a file and a place in it; a broken file is reported, not fatal", () => {
  const scoped = searchFiles(files, nodes, { ...options, query: "/api/", scope: ["steps", "1"] }, "flows/browse.yaml").hits;
  assert.deepEqual(scoped.map((h) => h.value), ["/api/pay"]);
  const broken = searchFiles([...files, { file: "flows/bad.yaml", text: "steps: [\n" }], nodes, { ...options, query: "api" });
  assert.equal(broken.errors.length, 1);
  assert.ok(broken.hits.length > 0);
  assert.throws(() => searchFiles(files, nodes, { ...options, regex: true, query: "[" }));
});

test("results group by flow and element, and show the matching line with the replacement", () => {
  const { hits } = searchFiles(files, nodes, { ...options, query: "api" });
  const groups = groupHits(hits, nodes);
  assert.deepEqual(groups.map((g) => [g.label, g.elements.map((e) => e.owner.label), g.count]), [
    ["Browse", ["Homepage", "Pay"], 4],
    ["client", ["client"], 1],
  ]);
  const body = hits.find((h) => h.path.at(-1) === "text")!;
  const line = hitLine(body.value, { ...options, query: "api" }, "API");
  assert.equal(line.offset, 1, "the second line of the body holds the match");
  assert.deepEqual(line.parts, [{ text: "pay with ", kind: "text" }, { text: "api", kind: "match" }, { text: "API", kind: "insert" }, { text: " key", kind: "text" }]);
  assert.equal(hitFileLine(body, line.offset), 14, "a block scalar's lines start below its key");
  const regex = hitLine("/old/123 and /old/4", { ...options, regex: true, query: "/old/(\\d+)" }, "/new/$1");
  assert.deepEqual(regex.parts.filter((p) => p.kind === "insert").map((p) => p.text), ["/new/123", "/new/4"]);
  const whole = searchFiles(files, nodes, { ...options, query: "pay", wholeWord: true }).hits.map((h) => h.value);
  assert.ok(whole.includes("Pay") && whole.includes("/api/pay"), "a slash is a word boundary");
  assert.ok(!searchFiles(files, nodes, { ...options, query: "pa", wholeWord: true }).hits.length);
});

test("the flag panel's kinds come from one pass over the outline", () => {
  assert.deepEqual(elementKinds(nodes), ["flow", "headerProfile", "profile", "request", "test", "transaction", "workload"]);
  const big = [node("flow", ["flows", "f"], "F", undefined, Array.from({ length: 5000 }, (_, i) => node(i % 2 ? "request" : "think", ["flows", "f", "steps", String(i), "request"], `R${i}`)))];
  const start = performance.now();
  assert.deepEqual(elementKinds(big), ["flow", "request", "think"]);
  assert.ok(performance.now() - start < 100);
});
