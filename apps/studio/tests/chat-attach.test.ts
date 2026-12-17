import { test } from "node:test";
import assert from "node:assert/strict";
import { get } from "svelte/store";
import { chatAttachment } from "../src/lib/chat-attach.ts";
import type { ChatTransfer } from "../src/lib/chat-link.ts";

function snapshot(draft: string): ChatTransfer {
  return {
    index: { chats: [], active: "a", open: ["a"] }, unread: {},
    tabs: { a: {
      draft, screenshot: null, choice: {}, held: false, queueId: 1,
      queue: [{ id: "queued-1", text: "pending" }], editing: "", editText: "", error: "",
    } },
  };
}

test("a delayed acknowledgement locks editing and queue delivery until the detached panel goes away", async () => {
  const reply = Promise.withResolvers<boolean>();
  const sent: ChatTransfer[] = [];
  const attachment = chatAttachment(
    () => snapshot("original"),
    async transfer => { sent.push(transfer); return reply.promise; },
    async () => assert.fail("must not discard while attaching"),
  );
  const pending = attachment.attach();
  assert.deepEqual(get(attachment), { locked: true, attached: false, error: "" });
  await attachment.attach();
  await attachment.close(true);
  assert.deepEqual(sent, [snapshot("original")]);
  reply.resolve(true);
  await pending;
  assert.deepEqual(get(attachment), { locked: true, attached: true, error: "" });
});

test("retry clears the discard warning and ignores native close while handing back the revised draft", async () => {
  let draft = "original";
  const sent: string[] = [];
  let closes = 0;
  const retry = Promise.withResolvers<boolean>();
  const attachment = chatAttachment(
    () => snapshot(draft),
    async transfer => {
      sent.push(transfer.tabs.a.draft);
      if (sent.length === 1) throw new Error("unreachable");
      return retry.promise;
    },
    async () => { closes++; },
  );
  await attachment.close(true);
  assert.match(get(attachment).error, /discard unsent messages/);
  assert.equal(get(attachment).locked, false);
  draft = "revised";
  const pending = attachment.attach();
  assert.equal(get(attachment).error, "");
  await attachment.close(true);
  assert.equal(closes, 0);
  assert.equal(get(attachment).locked, true);
  assert.deepEqual(sent, ["original", "revised"]);
  retry.resolve(true);
  await pending;
  assert.equal(get(attachment).attached, true);
});

test("only a visible discard warning permits closing with an unsent draft", async () => {
  let busy = false, closes = 0;
  const attachment = chatAttachment(
    () => { if (busy) throw new Error("Chat is updating"); return snapshot("unsent"); },
    async () => false,
    async () => { closes++; },
  );
  await attachment.attach();
  assert.match(get(attachment).error, /discard unsent messages/);
  busy = true;
  await attachment.attach();
  assert.equal(get(attachment).error, "Error: Chat is updating");
  await attachment.close(true);
  assert.equal(closes, 0);
  busy = false;
  await attachment.close(true);
  assert.match(get(attachment).error, /discard unsent messages/);
  await attachment.close(true);
  assert.equal(closes, 1);
});
