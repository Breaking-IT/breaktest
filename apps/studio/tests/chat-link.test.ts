import { test } from "node:test";
import assert from "node:assert/strict";
import { chatLink, type ChatTransfer } from "../src/lib/chat-link.ts";

test("moving chat carries drafts, pending edits and attachment bytes without sharing references", async t => {
  const name = crypto.randomUUID();
  const file = new File(["image bytes"], "screen.png", { type: "image/png" });
  const transfer: ChatTransfer = {
    index: { chats: [], active: "a", open: ["a"] }, unread: {},
    tabs: { a: {
      draft: "unsent", screenshot: file, choice: {model:"chosen"}, held:true, queueId:1,
      queue:[{id:"queued-1",text:"pending",screenshot:file}], editing:"queued-1", editText:"revision", error:"",
    } },
  };
  const chat = chatLink(name, async message => {
    assert.equal(message.type, "attach");
    assert.equal(message.transfer.tabs.a.draft, "unsent");
    assert.equal(message.transfer.tabs.a.editText, "revision");
    assert.equal(await message.transfer.tabs.a.queue[0].screenshot?.text(), "image bytes");
    assert.equal(await message.transfer.tabs.a.screenshot?.text(), "image bytes");
    return true;
  });
  const main = chatLink(name, () => {});
  t.after(() => { main.close(); chat.close(); });
  const returned = main.request({type:"attach",path:"project",transfer});
  transfer.tabs.a.draft = "later";
  assert.equal(await returned, true);
});

test("chat routes simultaneous requests both ways, including save failures and window closure", async t => {
  const name = crypto.randomUUID();
  const main = chatLink(name, () => { throw new Error("could not save"); });
  const chat = chatLink(name, message => message.type === "ask");
  t.after(() => { main.close(); chat.close(); });
  await Promise.all([
    assert.rejects(chat.request({type:"sync",path:"project"}), /could not save/),
    main.request({type:"ask",path:"project",prompt:"check"}).then(ok => assert.equal(ok,true)),
  ]);
  const waiting = main.request({type:"ask",path:"project",prompt:"check"});
  main.close();
  await assert.rejects(waiting,/closed/);
});
