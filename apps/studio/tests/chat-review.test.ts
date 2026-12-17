import { test } from "node:test";
import assert from "node:assert/strict";
import { reviewDiff } from "../src/lib/chat-review.ts";

test("turn review counts added and removed lines without treating a final newline as a line", () => {
  const change = reviewDiff({before:"same\nold\n", after:"same\nnew\nmore\n"});
  assert.equal(change.change,"Modified");
  assert.equal(change.added,2);
  assert.equal(change.removed,1);
  assert.deepEqual(change.diff.map(l=>l.op),["same","removed","added","added"]);
});

test("turn review distinguishes absent files, empty files and newline-only changes", () => {
  assert.equal(reviewDiff({before:null,after:""}).change,"Added");
  assert.equal(reviewDiff({before:"",after:null}).change,"Deleted");
  assert.equal(reviewDiff({before:"a\nb\n",after:null}).removed,2);
  assert.deepEqual(reviewDiff({before:"a\n",after:"a"}).notes,["Final newline removed"]);
  assert.deepEqual(reviewDiff({before:"a\r\n",after:"a\n"}).notes,["Line endings changed"]);
});
