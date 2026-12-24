import { test } from "node:test";
import assert from "node:assert/strict";
import { constrain, project, worldView, zoomAt } from "../src/lib/generator-map/camera.ts";
import { estimate, regions, usd } from "../src/lib/cloud-pricing.ts";
import { awsLocation } from "../src/lib/cloud-startup.ts";

test("the C8g region catalog has unique visible pins and rates for both sizes", () => {
  const ids = new Set(regions.map(r => r.id));
  assert.equal(ids.size, regions.length);
  assert.ok(!ids.has("me-central-1") && !ids.has("me-south-1"));
  for (const r of regions) {
    const {x,y} = project(r);
    assert.ok(x > 0 && x < 900 && y > 0 && y < 375, r.id);
    assert.ok(r["c8g.medium"] > 0 && r["t4g.medium"] > 0);
  }
  assert.equal(usd(estimate("c8g.medium",2,true,"eu-central-2").total), "$4.09");
  assert.notEqual(awsLocation("us-east-1"), awsLocation("eu-central-2"));
});

test("zoom anchors the cursor, caps magnification and resets pan", () => {
  const anchor = {x:.52,y:.24};
  const view = zoomAt(worldView, 4, anchor);
  assert.equal(view.x + 900*anchor.x/view.zoom, 900*anchor.x);
  assert.equal(view.y + 375*anchor.y/view.zoom, 375*anchor.y);
  assert.equal(zoomAt(view, 100, anchor).zoom, 16);
  assert.deepEqual(constrain(-20,500,2), {x:0,y:187.5,zoom:2});
  assert.deepEqual(zoomAt(view, .1, anchor), worldView);
});
