import { test } from "node:test";
import assert from "node:assert/strict";
import { suggestSamplerRewrite } from "../src/lib/sampler-rewrite.ts";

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
