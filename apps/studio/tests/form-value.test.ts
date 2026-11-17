// The form model as plain data (form-value.ts): edits make a new value, keep the order of keys,
// share what they do not change and keep scalars as the type they are.
import { test } from "node:test";
import assert from "node:assert/strict";
import { addIn, deleteIn, getIn, hasIn, isEmpty, moveIn, plain, renameIn, setIn } from "../src/lib/form-value.ts";
import { placeKey } from "../src/lib/key-order.ts";
import { editFormValue } from "../src/lib/form-schema.ts";
import { typescriptOutline } from "../src/lib/typescript-plan.ts";
import { applyForm, formModel } from "../src/lib/typescript-forms.ts";

test("set: a replaced key keeps its place, a new key goes last, the original is not changed", () => {
  const data = { a: 1, b: { c: 2, d: 3 }, e: [1, 2] };
  const replaced = setIn(data, ["b", "c"], 20) as any;
  assert.deepEqual(Object.keys(replaced), ["a", "b", "e"]);
  assert.deepEqual(Object.keys(replaced.b), ["c", "d"]);
  assert.equal(replaced.b.c, 20);
  const added = setIn(data, ["b", "x"], "new") as any;
  assert.deepEqual(Object.keys(added.b), ["c", "d", "x"]);
  // Nothing changes in place, and what did not change is shared.
  assert.deepEqual(data, { a: 1, b: { c: 2, d: 3 }, e: [1, 2] });
  assert.equal(added.e, data.e);
  assert.notEqual(added.b, data.b);
});

test("set: missing objects and lists are made on the way; a number makes a list", () => {
  assert.deepEqual(setIn({}, ["request", "extract", "token", "regex"], "x"), { request: { extract: { token: { regex: "x" } } } });
  assert.deepEqual(setIn({ r: {} }, ["r", "assert", 0, "status"], 200), { r: { assert: [{ status: 200 }] } });
  assert.deepEqual(setIn(undefined, ["a"], 1), { a: 1 });
  assert.deepEqual(setIn(null, [0], "x"), ["x"]);
  assert.deepEqual(setIn({ a: 1 }, [], { b: 2 }), { b: 2 });
  // A text path segment of digits indexes a list, as the outline's paths are written.
  assert.deepEqual(setIn({ steps: [{ think: "1s" }] }, ["steps", "0", "think"], "2s"), { steps: [{ think: "2s" }] });
  // An index past the end fills the gap with null, as JSON writes a hole.
  assert.deepEqual(setIn({ l: [1] }, ["l", 3], 4), { l: [1, null, null, 4] });
});

test("set: through a value that is not an object or a list is an error", () => {
  assert.throws(() => setIn({ a: "text" }, ["a", "b"], 1), /Expected a collection at a/);
  assert.throws(() => setIn({ a: null }, ["a", "b"], 1), /Expected a collection at a/);
  assert.throws(() => setIn({ a: [] }, ["a", "x"], 1), /valid index/);
  assert.throws(() => setIn("text", ["a"], 1), /Expected a collection/);
});

test("delete: a key or an item goes, a list closes the gap, nothing to take out is no change", () => {
  const data = { a: 1, b: 2, c: 3, l: ["x", "y", "z"] };
  assert.deepEqual(Object.keys(deleteIn(data, ["b"])), ["a", "c", "l"]);
  assert.deepEqual((deleteIn(data, ["l", 1]) as any).l, ["x", "z"]);
  assert.deepEqual((deleteIn(data, ["l", "0"]) as any).l, ["y", "z"]);
  // The same value back when there is nothing there, also through a missing or scalar parent.
  for (const path of [["missing"], ["missing", "deeper"], ["a", "b"], ["l", 7], ["l", -1], []]) assert.equal(deleteIn(data, path), data, path.join("."));
  assert.equal(deleteIn("text", ["a"]), "text");
  assert.deepEqual(data, { a: 1, b: 2, c: 3, l: ["x", "y", "z"] });
});

test("rename keeps the place of the key; a taken name is refused", () => {
  const data = { extract: { first: 1, token: { regex: "a" }, last: 3 } };
  const renamed = renameIn(data, ["extract"], "token", "csrf") as any;
  assert.deepEqual(Object.keys(renamed.extract), ["first", "csrf", "last"]);
  assert.equal(renamed.extract.csrf, data.extract.token);
  assert.throws(() => renameIn(data, ["extract"], "token", "last"), /already exists/);
  assert.equal(renameIn(data, ["extract"], "gone", "x"), data);
  assert.equal(renameIn(data, ["extract"], "token", "token"), data);
  assert.equal(renameIn(data, ["missing"], "a", "b"), data);
});

test("lists: items are added, made when missing, and moved", () => {
  assert.deepEqual(addIn({ a: [1] }, ["a"], 2), { a: [1, 2] });
  assert.deepEqual(addIn({}, ["a"], { status: 200 }), { a: [{ status: 200 }] });
  // A value that is not a list is replaced by a list of the item.
  assert.deepEqual(addIn({ a: "x" }, ["a"], 1), { a: [1] });
  const flows = { flows: ["a", "b", "c"] };
  assert.deepEqual(moveIn(flows, ["flows"], 0, 1), { flows: ["b", "a", "c"] });
  assert.deepEqual(moveIn(flows, ["flows"], 2, 1), { flows: ["a", "c", "b"] });
  assert.equal(moveIn(flows, ["flows"], 5, 1), flows);
  const none = {};
  assert.equal(moveIn(none, ["flows"], 0, 1), none);
});

test("get and has read data; unset is not the same as null", () => {
  const data = { a: null, b: { c: [0, false, ""] } };
  assert.equal(getIn(data, ["a"]), null);
  assert.equal(getIn(data, ["x"]), undefined);
  assert.equal(hasIn(data, ["a"]), true);
  assert.equal(hasIn(data, ["x"]), false);
  assert.equal(getIn(data, ["b", "c", 1]), false);
  assert.equal(getIn(data, ["b", "c", "2"]), "");
  assert.equal(getIn(data, ["b", "c", 3]), undefined);
  assert.equal(getIn(data, ["b", "c", "x"]), undefined);
  assert.equal(getIn(data, ["a", "deeper"]), undefined);
  // Keys of the prototype are not members.
  assert.equal(getIn({}, ["toString"]), undefined);
  assert.equal(isEmpty({}), true);
  assert.equal(isEmpty([]), true);
  assert.equal(isEmpty({ a: 1 }), false);
  assert.equal(isEmpty(null), false);
  assert.equal(isEmpty(""), false);
});

test("values stay the type they are: text that looks like a number, a boolean or null stays text", () => {
  let data: any = {};
  for (const [key, value] of [["zero", "001"], ["yes", "true"], ["nil", "null"], ["exp", "1e3"], ["empty", ""], ["n", 7], ["f", 1.5], ["b", false], ["z", null]] as const) data = setIn(data, [key], value);
  assert.deepEqual(data, { zero: "001", yes: "true", nil: "null", exp: "1e3", empty: "", n: 7, f: 1.5, b: false, z: null });
  // Undefined is written as JSON writes it: a member goes, a list item and a value are null.
  assert.deepEqual(setIn({}, ["a"], undefined), { a: null });
  assert.deepEqual(setIn({}, ["a"], { keep: 1, drop: undefined, list: [1, undefined] }), { a: { keep: 1, list: [1, null] } });
  assert.deepEqual(plain({ b: undefined, a: [undefined] }), { a: [null] });
  // A value put in is a copy: changing the original later does not change the model.
  const inserted = { min: "1s" };
  const model = setIn({}, ["think"], inserted) as any;
  inserted.min = "9s";
  assert.equal(model.think.min, "1s");
  // `__proto__` is a key like any other, never the prototype.
  const odd = setIn({}, ["__proto__"], { polluted: true }) as any;
  assert.deepEqual(Object.keys(odd), ["__proto__"]);
  assert.equal(({} as any).polluted, undefined);
  assert.equal(Object.getPrototypeOf(odd), Object.prototype);
});

test("unset and empty are different edits: empty text is written, a reset takes the option out", () => {
  const at = ["flows", "flow", "steps", 0, "request", "name"];
  const data = { flows: { flow: { steps: [{ request: { path: "/", name: "Home" } }] } } };
  assert.deepEqual(getIn(editFormValue(data, at, ""), at.slice(0, -1)), { path: "/", name: "" });
  assert.deepEqual(getIn(editFormValue(data, at, undefined, true), at.slice(0, -1)), { path: "/" });
});

test("keys the UI adds go where a person writes them", () => {
  const test = { duration: "1m", flows: [] };
  assert.deepEqual(Object.keys((placeKey({ tests: { t: test } }, ["tests", "t"], "profile", "acc") as any).tests.t), ["duration", "profile", "flows"]);
  const entry = { flow: "browse", stages: [{ users: 1 }], arrivals: "random" };
  const placed = placeKey({ tests: { t: { flows: [entry] } } }, ["tests", "t", "flows", 0], "pacing", "5s") as any;
  assert.deepEqual(Object.keys(placed.tests.t.flows[0]), ["flow", "stages", "pacing", "arrivals"]);
  const profile = { default: true, http: {}, variables: {} };
  assert.deepEqual(Object.keys((placeKey({ profiles: { p: profile } }, ["profiles", "p"], "cookies", false) as any).profiles.p), ["default", "http", "cookies", "variables"]);
  // A flow of a project is a whole file: its keys are at the top.
  assert.deepEqual(Object.keys(placeKey({ name: "F", steps: [] }, [], "onError", "stop") as any), ["name", "onError", "steps"]);
  // A key that is there keeps its place; one without a rule, or in a mapping without one, goes last.
  assert.deepEqual(Object.keys((placeKey({ tests: { t: { flows: [], duration: "1m" } } }, ["tests", "t"], "flows", [1]) as any).tests.t), ["flows", "duration"]);
  assert.deepEqual(Object.keys((placeKey({ tests: { t: test } }, ["tests", "t"], "other", 1) as any).tests.t), ["duration", "flows", "other"]);
  assert.deepEqual(placeKey({}, ["profiles", "p"], "cookies", true), { profiles: { p: { cookies: true } } });
});

// What the form model gives the code: the same edits as the YAML text model gave, byte for byte.
const source = `import { flow } from "breaktest";
export default flow({ name: "F" }, async (vu) => {
    await vu.get("/items", { query: { page: 1, code: "001" }, headers: { "x-a": "1" } });
});`;
const all = (nodes: any[]): any[] => nodes.flatMap((n) => [n, ...all(n.children)]);
const request = (text: string) => all(typescriptOutline(text).outline).find((n) => n.kind === "request");
const at = ["flows", "flow", "steps", 0, "request"];

test("typed scalars reach the code as their type, and an unchanged model changes nothing", () => {
  const node = request(source), model = formModel(source, node)!;
  assert.deepEqual(getIn(model.data, at), { path: "/items", query: { page: 1, code: "001" }, headers: { "x-a": "1" } });
  assert.equal(applyForm(source, source, node, model.data), source);
  assert.equal(applyForm(source, source, node, structuredClone(model.data)), source);
  // Text stays text, numbers and booleans stay what they are, null is written as null.
  let data = setIn(model.data, [...at, "query", "code"], "007");
  data = setIn(data, [...at, "query", "page"], 2);
  data = setIn(data, [...at, "query", "all"], true);
  data = setIn(data, [...at, "query", "none"], null);
  assert.equal(applyForm(source, source, node, data), source.replace('query: { page: 1, code: "001" }', 'query: { page: 2, code: "007", all: true, none: null }'));
  // Text that looks like a number is written as text.
  assert.equal(applyForm(source, source, node, setIn(model.data, [...at, "query", "page"], "2")), source.replace("page: 1", 'page: "2"'));
  // A member taken out goes from the code; a header value set to empty text is written as such.
  assert.equal(applyForm(source, source, node, deleteIn(model.data, [...at, "query", "page"])), source.replace("page: 1, ", ""));
  assert.equal(applyForm(source, source, node, setIn(model.data, [...at, "headers", "x-a"], "")), source.replace('"x-a": "1"', '"x-a": ""'));
  // A member set to undefined is as good as taken out (as JSON writes it).
  assert.equal(applyForm(source, source, node, setIn(model.data, [...at, "query"], { page: 1, code: undefined })), source.replace(', code: "001"', ""));
});

test("a query parameter or form field value is always written as text", async () => {
  const src = await import("node:fs").then((fs) => fs.readFileSync(new URL("../src/lib/Inspector.svelte", import.meta.url), "utf8"));
  const table = src.slice(src.indexOf("{#snippet pairs("), src.indexOf("{/snippet}", src.indexOf("{#snippet pairs(")));
  assert.ok(!/typed\(/.test(table), "the pairs table converts values");
});
