import assert from "node:assert/strict";
import test from "node:test";
import { droppedPack, isPack, unpackNotes } from "../src/lib/pack-open.ts";

test("a .btz is a pack, whatever the case of its extension", () => {
  assert.ok(isPack("/work/shop.btz") && isPack("C:\\work\\Shop.BTZ"));
  assert.ok(!isPack("/work/shop.btz.part") && !isPack("/work/breaktest.config.ts"));
});

test("one pack dropped outside the explorer's folders opens; on a folder it is copied in", () => {
  assert.equal(droppedPack(["/work/shop.btz"], false), "/work/shop.btz");
  assert.equal(droppedPack(["/work/shop.btz"], true), null);
  assert.equal(droppedPack(["/work/shop.btz", "/work/other.btz"], false), null);
  assert.equal(droppedPack(["/work/users.csv"], false), null);
});

test("the notes after unpacking name the data files the pack left out", () => {
  const unpacked = { folder: "/work/shop", config: "/work/shop/breaktest.config.ts", files: ["breaktest.config.ts"], engine: "0.0.3" };
  assert.deepEqual(unpackNotes(unpacked), []);
  const notes = unpackNotes({ ...unpacked, copied: ["data/a.csv"], missing: ["data/b.csv", "data/c.csv"] });
  assert.equal(notes.length, 2);
  assert.match(notes[0], /without data\/a\.csv; it was found beside the pack and copied/);
  assert.match(notes[1], /Copy data\/b\.csv, data\/c\.csv into \/work\/shop, at those paths/);
});
