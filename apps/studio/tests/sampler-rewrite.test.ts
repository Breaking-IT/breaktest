import { test } from "node:test";
import assert from "node:assert/strict";
import { browserRewriteSuggestions, suggestSamplerRewrite } from "../src/lib/sampler-rewrite.ts";

test("groups release hashes and keeps the asset identity", () => {
  const { pattern, replacement } = suggestSamplerRewrite("GET /polyfills-7HTTMQ6T.js");
  const rule = new RegExp(pattern);
  assert.equal(replacement, "GET /polyfills-{hash}.js");
  assert.ok(rule.test("GET /polyfills-ABCDEFGH.js"));
  assert.ok(rule.test("GET /polyfills-7HTTMQ6T.js"));
  for (const other of ["GET /polyfills-7HTTMQ6T.css", "GET /main-7HTTMQ6T.js", "GET /polyfills-latest.js"]) assert.ok(!rule.test(other));
  assert.equal(suggestSamplerRewrite("GET /42/main.4c02bfda.css").replacement, "GET /{id}/main.{hash}.css");
});

test("keeps descriptive suffixes, dates and unrelated extensions literal", () => {
  for (const name of ["GET /main-polyfills.js", "GET /main-20261205.js", "GET /main-7HTTMQ6T.jpg", "GET /main-es2015.js"]) {
    assert.equal(suggestSamplerRewrite(name).replacement, name);
  }
  assert.equal(suggestSamplerRewrite("GET /guide/42/7.svg").replacement, "GET /guide/{id}/{id}.svg");
});

test("groups WebTV channel IDs and embedded UUIDs in the same rule", () => {
  const uuid = "4dd2d118-eaea-11f1-8a0e-c948f7e1decb";
  const prefix = "OPTIONS clientapi.tv.delta.nl/guide/";
  const { pattern, replacement } = suggestSamplerRewrite(prefix + "1/details/P~" + uuid);
  assert.equal(replacement, prefix + "{id}/details/P~{uuid}");
  const rule = new RegExp(pattern);
  assert.ok(rule.test(prefix + "42/details/P~550E8400-E29B-41D4-A716-446655440000"));
  assert.ok(!rule.test(prefix + "42/details/Q~" + uuid));
  assert.ok(!rule.test(prefix + "42/details/P~" + uuid.slice(1)));
  assert.equal(suggestSamplerRewrite("GET /" + uuid + "/" + uuid + ".js").replacement, "GET /{uuid}/{uuid}.js");
  const longer = "GET /" + uuid + "z";
  assert.equal(suggestSamplerRewrite(longer).replacement, longer);
});

test("ranks distinct browser names and suggests a release hash from a single observation", () => {
  const request = (name: string) => ({ kind: "request", resourceType: "image", name });
  const rows = [
    { flow: "webtv" }, request("GET /main-7HTTMQ6T.js"), request("GET /logos/1.svg"),
    request("GET /logos/1.svg"), request("GET /logos/2.svg"), request("GET /v/1"),
    { kind: "request", name: "GET /v/2" }, request("GET /favicon.ico"),
  ];
  assert.deepEqual(browserRewriteSuggestions(rows).map(s => [s.index, s.replacement, s.distinct]), [
    [2, "GET /logos/{id}.svg", 2], [1, "GET /main-{hash}.js", 1],
  ]);
});

test("groups mixed-case Nuxt CSS hashes under their original chunk prefix", () => {
  const prefix = "GET /_nuxt/nlo_2_";
  const tokens = ["6rYzKuuW", "Xg6HxYYZ", "DattxJVj", "BJfvmB44", "DTzpMsPl", "CSllNfzo", "HlDDoEab", "BNIJgwRK", "D23DYP4h", "CrFUEsXB", "_nWq08kc", "CsJEeix6", "LYQI4xEr", "BPSJGkBk", "Bh3aPIrd", "DWqcUOzU", "DX6E6gav", "CkEkaZb8"];
  const rows = tokens.map(hash => ({ kind: "request", resourceType: "stylesheet", name: prefix + hash + ".css" }));
  const rule = suggestSamplerRewrite(rows[0].name);
  assert.equal(rule.replacement, prefix + "{hash}.css");
  for (const row of rows) {
    assert.deepEqual(suggestSamplerRewrite(row.name), rule);
    assert.ok(new RegExp(rule.pattern).test(row.name));
  }
  assert.deepEqual(browserRewriteSuggestions(rows).map(s => s.distinct), [tokens.length]);
  assert.ok(!new RegExp(rule.pattern).test("GET /_nuxt/nlo_3_DattxJVj.css"));
  for (const name of ["GET /_nuxt/settings.css", "GET /static/nlo_2_DattxJVj.css"]) {
    assert.equal(suggestSamplerRewrite(name).replacement, name);
  }
});
