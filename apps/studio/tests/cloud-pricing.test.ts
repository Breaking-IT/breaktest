import { test } from "node:test";
import assert from "node:assert/strict";
import { estimate, usd } from "../src/lib/cloud-pricing.ts";

test("private fleet pays infrastructure only, rounded after multiplication", () => {
  const cost = estimate("c8g.medium", 20, false);
  assert.equal(usd(cost.total), "$0.92");
  assert.equal(cost.software, 0);
  assert.equal(cost.total, cost.infrastructure);
});

test("Marketplace charges the same software fee for both sizes", () => {
  const http = estimate("c8g.medium", 20, true);
  const browser = estimate("t4g.medium", 20, true);
  assert.equal(usd(http.total), "$40.72");
  assert.equal(usd(browser.total), "$40.59");
  assert.equal(usd(http.software), "$39.80");
  assert.equal(browser.software, http.software);
});
