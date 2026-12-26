import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { filterOptions, suggestions, moveIndex, typeahead, TypeBuffer, placeList, type DropdownOption } from "../src/lib/dropdown.ts";

const options: DropdownOption[] = [
  { value: "", label: "Default (auto)" },
  { value: "get", label: "GET" },
  { value: "gone", label: "Gone", disabled: true },
  { value: "head", label: "HEAD" },
  { value: "post", label: "POST" },
  { value: "put", label: "PUT" },
  { value: "last", label: "Last", disabled: true },
];

test("arrow keys, Home and End skip disabled options and stop at the ends", () => {
  assert.equal(moveIndex(options, 1, "ArrowDown"), 3);
  assert.equal(moveIndex(options, 3, "ArrowUp"), 1);
  assert.equal(moveIndex(options, 5, "ArrowDown"), 5);
  assert.equal(moveIndex(options, 0, "ArrowUp"), 0);
  assert.equal(moveIndex(options, 3, "Home"), 0);
  assert.equal(moveIndex(options, 0, "End"), 5);
  assert.equal(moveIndex(options, -1, "ArrowDown"), 0);
  assert.equal(moveIndex(options, -1, "ArrowUp"), 5);
  assert.equal(moveIndex(options, 0, "PageDown", 3), 4);
  assert.equal(moveIndex(options, 5, "PageUp", 10), 0);
  assert.equal(moveIndex(options, 3, "x"), 3);
  assert.equal(moveIndex([{ value: "a", label: "A", disabled: true }], -1, "ArrowDown"), -1);
});

test("type-ahead finds by prefix, cycles on a repeated letter and skips disabled options", () => {
  assert.equal(typeahead(options, 0, "p"), 4);
  assert.equal(typeahead(options, 4, "p"), 5, "the same letter again moves to the next match");
  assert.equal(typeahead(options, 5, "p"), 4, "and wraps round");
  assert.equal(typeahead(options, 4, "pu"), 5, "a longer query narrows");
  assert.equal(typeahead(options, 4, "po"), 4, "a longer query keeps a current option that still matches");
  assert.equal(typeahead(options, 0, "pp"), 4, "a repeated letter cycles rather than looking for 'pp'");
  assert.equal(typeahead(options, 1, "g"), 1, "Gone is disabled, so GET stays");
  assert.equal(typeahead(options, 0, "de"), 0);
  assert.equal(typeahead(options, 0, "z"), -1);
  assert.equal(typeahead(options, 0, ""), -1);
});

test("the type buffer collects keys until a pause", () => {
  const buffer = new TypeBuffer(500);
  assert.equal(buffer.add("p", 1000), "p");
  assert.equal(buffer.add("u", 1200), "pu");
  assert.ok(buffer.active(1300));
  assert.equal(buffer.add("h", 2000), "h");
  assert.ok(!buffer.active(2600));
  buffer.clear();
  assert.ok(!buffer.active(2001));
});

test("the list opens below, flips up when there is more room above, and scrolls when long", () => {
  const viewport = { width: 1000, height: 800 };
  const below = placeList({ top: 100, bottom: 124, left: 50, width: 120 }, 200, 150, viewport);
  assert.deepEqual([below.up, below.top, below.maxHeight, below.left], [false, 127, 200, 50]);
  const up = placeList({ top: 700, bottom: 724, left: 50, width: 120 }, 200, 150, viewport);
  assert.ok(up.up);
  assert.equal(up.top, 700 - 3 - 200);
  const long = placeList({ top: 100, bottom: 124, left: 50, width: 120 }, 2000, 150, viewport);
  assert.equal(long.maxHeight, 340, "a long list is capped and scrolls");
  const tight = placeList({ top: 60, bottom: 84, left: 50, width: 120 }, 300, 150, { width: 1000, height: 200 });
  assert.ok(!tight.up);
  assert.equal(tight.maxHeight, 200 - 84 - 3 - 6, "no room either way: below, as high as fits");
  const right = placeList({ top: 100, bottom: 124, left: 950, width: 40 }, 100, 200, viewport);
  assert.equal(right.left, 1000 - 6 - 200, "kept inside the window's right edge");
});

test("model searches match partial IDs and display names", () => {
  const models = [
    {value: "", label: "Default", hint: "vendor/fast-v2, as configured"},
    {value: "vendor/fast-v2", label: "vendor/fast-v2", hint: "Swift Runner"},
  ];
  for (const query of ["FAST", " runner "]) {
    assert.deepEqual(filterOptions(models, query), [models[1]]);
  }
  assert.deepEqual(filterOptions(models, "missing"), []);
  assert.deepEqual(filterOptions(models, ""), models);
});

test("every drop-down is Studio's own, not the system's", () => {
  const src = new URL("../src/", import.meta.url);
  const native = readdirSync(src, { recursive: true, encoding: "utf8" })
    .filter((file) => file.endsWith(".svelte"))
    .filter((file) => /<(select|datalist)[\s>]/.test(readFileSync(new URL(file.replaceAll("\\", "/"), src), "utf8").replace(/<script[\s\S]*?<\/script>/g, "")));
  assert.deepEqual(native, [], "use Dropdown.svelte or suggest.ts");
});

test("suggestions that start with the text come first, and a finished text has none", () => {
  const names = ["Accept", "Content-Type", "Accept-Language", "X-Accept", "Accept"];
  assert.deepEqual(suggestions(names, ""), ["Accept", "Content-Type", "Accept-Language", "X-Accept"]);
  assert.deepEqual(suggestions(names, "acc"), ["Accept", "Accept-Language", "X-Accept"]);
  assert.deepEqual(suggestions(names, "content-type"), []);
  assert.deepEqual(suggestions(names, "zz"), []);
});
