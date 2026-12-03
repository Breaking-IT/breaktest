import assert from "node:assert/strict";
import test from "node:test";
import { AUTO_KEY, CHECK_EVERY_MS, OFFERED_KEY, automatic, blocker, busy, checkMessage, downloaded, dueOnFocus, footerLabel, initial, offerOnce, reduce, setAutomatic, unsavedNote, type UpdateAction, type UpdateCheck, type UpdateEvent, type UpdateState } from "../src/lib/update.ts";
import { mockUpdate } from "../src/lib/mock-update.ts";

const store = (values: Record<string, string> = {}) => ({
  values,
  getItem: (key: string) => values[key] ?? null,
  setItem: (key: string, value: string) => { values[key] = value; },
});
const available: UpdateCheck = { current: "0.1.0", latest: "0.2.0", newer: true, installable: true, reason: null };
const latest: UpdateCheck = { current: "0.2.0", latest: "0.2.0", newer: false, installable: true, reason: null };
const run = (actions: UpdateAction[], from: UpdateState = initial()) => actions.reduce(reduce, from);

test("a newer version is offered once per version", () => {
  const kept = store();
  assert.equal(offerOnce(available, kept), true);
  assert.equal(kept.values[OFFERED_KEY], "0.2.0");
  assert.equal(offerOnce(available, kept), false, "the next check of the same version");
  assert.equal(offerOnce({ ...available, latest: "0.3.0" }, kept), true, "a version after it");
  assert.equal(offerOnce(latest, store()), false, "nothing newer");
  assert.equal(store().getItem(OFFERED_KEY), null);

  const shown = run([{ type: "checked", check: available, offer: true }]);
  assert.equal(shown.open, true);
  const quiet = run([{ type: "checked", check: available, offer: false }]);
  assert.equal(quiet.open, false, "offered before: no dialog");
  assert.equal(footerLabel(quiet), "Update to 0.2.0", "but the footer has it");
});

test("the footer's button stays after Later and reopens the offer", () => {
  const later = run([{ type: "checked", check: available, offer: true }, { type: "close" }]);
  assert.equal(later.open, false);
  assert.equal(footerLabel(later), "Update to 0.2.0");
  const reopened = reduce(later, { type: "open" });
  assert.equal(reopened.open, true);
  assert.equal(reopened.phase, "offer");
  // Nothing newer: no button, and nothing to open.
  const current = run([{ type: "checked", check: latest, offer: true }]);
  assert.equal(footerLabel(current), "");
  assert.equal(current.open, false);
  assert.equal(reduce(current, { type: "open" }).open, false);
  assert.equal(reduce(current, { type: "install" }).phase, "offer");
});

test("an install goes from the download through the installer to the restart", () => {
  let state = run([{ type: "checked", check: available, offer: true }, { type: "install" }]);
  assert.equal(state.phase, "downloading");
  assert.equal(busy(state), true);
  state = reduce(state, { type: "progress", phase: "download", done: 12_300_000, total: 98_000_000 });
  assert.deepEqual([state.done, state.total], [12_300_000, 98_000_000]);
  assert.equal(downloaded(state.done, state.total), "12.3 MB of 98.0 MB");
  // While busy the dialog cannot be closed, and a new check changes nothing but the answer.
  assert.equal(reduce(state, { type: "close" }).open, true);
  assert.equal(reduce(state, { type: "checked", check: { ...available, latest: "0.2.1" }, offer: true }).phase, "downloading");
  assert.equal(reduce(state, { type: "install" }), state, "one install at a time");
  state = reduce(state, { type: "progress", phase: "install" });
  assert.equal(state.phase, "installing");
  state = reduce(state, { type: "done", ok: true, restarting: true });
  assert.equal(state.phase, "restarting");
  assert.equal(reduce(state, { type: "refused", error: "x" }).phase, "restarting");
});

test("a cancelled install returns to the offer, a failed one offers to try again", () => {
  const downloading = run([{ type: "checked", check: available, offer: true }, { type: "install" }, { type: "progress", phase: "download", done: 5, total: 10 }]);
  const cancelled = reduce(downloading, { type: "done", ok: false, cancelled: true });
  assert.equal(cancelled.phase, "offer");
  assert.equal(cancelled.open, true);
  assert.equal(cancelled.done, 0);
  const failed = reduce(downloading, { type: "done", ok: false, cancelled: false, error: "the download of x is not the published file" });
  assert.equal(failed.phase, "failed");
  assert.match(failed.error!, /published file/);
  assert.equal(reduce(downloading, { type: "done", ok: false }).error, "The update could not be installed.");
  // Try again starts over; closing clears the error.
  assert.equal(reduce(failed, { type: "install" }).phase, "downloading");
  const closed = reduce(failed, { type: "close" });
  assert.deepEqual([closed.open, closed.phase, closed.error], [false, "offer", null]);
  // Could not even start (unsaved changes that did not save, or the shell refused).
  const refused = reduce(run([{ type: "checked", check: available, offer: false }]), { type: "refused", error: "an update is already being installed" });
  assert.deepEqual([refused.open, refused.phase], [true, "failed"]);
  // Events of no install are ignored.
  assert.equal(reduce(initial(), { type: "done", ok: true }).phase, "offer");
  assert.equal(reduce(initial(), { type: "progress", phase: "install" }).phase, "offer");
});

test("checks run automatically unless turned off, and on focus when the last is long ago", () => {
  const kept = store();
  assert.equal(automatic(kept), true, "on by default");
  setAutomatic(kept, false);
  assert.equal(kept.values[AUTO_KEY], "0");
  assert.equal(automatic(kept), false);
  setAutomatic(kept, true);
  assert.equal(automatic(kept), true);
  const now = 1_000_000_000;
  assert.equal(dueOnFocus(now - CHECK_EVERY_MS + 1, now), false);
  assert.equal(dueOnFocus(now - CHECK_EVERY_MS, now), true);
  assert.equal(dueOnFocus(null, now), true);
});

test("the settings say what a check found, and why Install waits", () => {
  assert.equal(checkMessage(latest), "You have the latest version 0.2.0");
  assert.equal(checkMessage(available), "BreakTest 0.2.0 is available (you have 0.1.0)");
  assert.match(blocker(true), /run is in progress/);
  assert.equal(blocker(false), "");
  assert.match(unsavedNote(true), /saved first/);
  assert.equal(unsavedNote(false), "");
  assert.equal(downloaded(1_500_000, 0), "1.5 MB");
});

test("the preview's stand-in reports a download, the installer and the restart", async () => {
  const preview = mockUpdate("available");
  const check = await preview.updateCheck();
  assert.deepEqual([check.newer, check.installable], [true, true]);
  assert.equal((await mockUpdate("manual").updateCheck()).installable, false);
  await assert.rejects(mockUpdate("offline").updateCheck());
  const events: UpdateEvent[] = [];
  const ended = new Promise<void>((resolve) => { void preview.updateInstall("0.2.0", (event) => { events.push(event); if (event.type === "done") resolve(); }); });
  await ended;
  let state = run([{ type: "checked", check, offer: true }, { type: "install" }, ...events]);
  assert.equal(state.phase, "restarting");
  assert.ok(events.some((event) => event.type === "progress" && event.phase === "install"));
  // Cancelled while it downloads.
  const cancelling = mockUpdate("available");
  const cancelled = new Promise<UpdateEvent>((resolve) => { void cancelling.updateInstall("0.2.0", (event) => { if (event.type === "done") resolve(event); }); });
  await cancelling.updateInstallCancel();
  state = reduce(run([{ type: "checked", check, offer: true }, { type: "install" }]), await cancelled);
  assert.equal(state.phase, "offer");
});
