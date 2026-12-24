import assert from "node:assert/strict";
import test from "node:test";
import { AUTO_KEY, CHECK_EVERY_MS, OFFERED_KEY, STARTING_TEXT, automatic, blocker, busy, checkMessage, dialogTitle, downloaded, dueOnFocus, footerLabel, initial, installingText, offerOnce, reduce, setAutomatic, unsavedNote, type UpdateAction, type UpdateCheck, type UpdateEvent, type UpdateReport, type UpdateState } from "../src/lib/update.ts";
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
  assert.match(blocker(false, true), /Terminate them first/);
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

test("on Windows the dialog says the installer is starting, not that it installed", () => {
  let state = run([{ type: "checked", check: available, offer: true }, { type: "install" }, { type: "progress", phase: "download", done: 10, total: 10 }, { type: "progress", phase: "install" }]);
  assert.equal(installingText(true), "Starting the installer…");
  assert.match(installingText(false), /password/);
  state = reduce(state, { type: "done", ok: true, cancelled: false, restarting: true, handedOff: true });
  assert.equal(state.phase, "starting");
  assert.equal(dialogTitle(state), "Updating to BreakTest 0.2.0");
  assert.doesNotMatch(dialogTitle(state), /Installed/);
  assert.match(STARTING_TEXT, /^Starting the installer… Studio will close and reopen\./);
  // Studio is closing: the dialog stays, and nothing turns it into a failure or a new install.
  assert.equal(busy(state), true);
  assert.equal(reduce(state, { type: "close" }), state);
  assert.equal(reduce(state, { type: "refused", error: "x" }).phase, "starting");
  assert.equal(reduce(state, { type: "install" }), state);
  // macOS and Linux waited for their installer: that one did install.
  const restarting = reduce(run([{ type: "checked", check: available, offer: true }, { type: "install" }, { type: "progress", phase: "install" }]), { type: "done", ok: true, restarting: true });
  assert.equal(dialogTitle(restarting), "Installed BreakTest 0.2.0");
  assert.equal(dialogTitle(run([{ type: "checked", check: available, offer: true }])), "BreakTest 0.2.0 is available (you have 0.1.0)");
});

const reportOf = (kind: UpdateReport["kind"], message: string, retry: boolean): UpdateReport =>
  ({ kind, message, version: "0.2.0", current: retry ? "0.1.0" : "0.2.0", retry, installable: true, reason: null });

test("at the start Studio says how the last install ended", () => {
  const updated = reduce(initial(), { type: "reported", report: reportOf("updated", "Updated to 0.2.0.", false) });
  assert.deepEqual([updated.open, updated.phase, updated.check], [true, "reported", null]);
  assert.equal(dialogTitle(updated), "BreakTest Studio was updated");
  assert.equal(footerLabel(updated), "", "nothing left to install");
  const closed = reduce(updated, { type: "close" });
  assert.deepEqual([closed.open, closed.report], [false, null]);

  const cancelled = reduce(initial(), { type: "reported", report: reportOf("cancelled", "The update to 0.2.0 was cancelled: the administrator prompt was declined.", true) });
  assert.equal(dialogTitle(cancelled), "Update cancelled");
  const failed = reduce(initial(), { type: "reported", report: reportOf("failed", "The update to 0.2.0 failed: the setup ended with exit code 5.", true) });
  assert.equal(dialogTitle(failed), "Update failed");
  // Try again installs the version of the report; after Close the footer still offers it.
  assert.deepEqual(failed.check, { current: "0.1.0", latest: "0.2.0", newer: true, installable: true, reason: null });
  const again = reduce(failed, { type: "install" });
  assert.deepEqual([again.phase, again.report], ["downloading", null]);
  assert.equal(footerLabel(reduce(failed, { type: "close" })), "Update to 0.2.0");
  // The footer's button turns the report into the offer.
  const offered = reduce(reduce(failed, { type: "close" }), { type: "open" });
  assert.deepEqual([offered.phase, offered.report], ["offer", null]);
  // A check made before wins; an install under way is not interrupted.
  const checked = run([{ type: "checked", check: { ...available, latest: "0.3.0" }, offer: false }]);
  assert.equal(reduce(checked, { type: "reported", report: reportOf("failed", "x", true) }).check?.latest, "0.3.0");
  const installing = run([{ type: "checked", check: available, offer: true }, { type: "install" }]);
  assert.equal(reduce(installing, { type: "reported", report: reportOf("failed", "x", true) }), installing);
});

test("the preview's stand-in hands over to the Windows setup and reports the last install once", async () => {
  const preview = mockUpdate("windows");
  const check = await preview.updateCheck();
  const events: UpdateEvent[] = [];
  await new Promise<void>((resolve) => { void preview.updateInstall("0.2.0", (event) => { events.push(event); if (event.type === "done") resolve(); }); });
  assert.equal(run([{ type: "checked", check, offer: true }, { type: "install" }, ...events]).phase, "starting");
  assert.equal(await preview.updateReported(), null);

  for (const [scenario, kind, retry] of [["updated", "updated", false], ["cancelled", "cancelled", true], ["install-failed", "failed", true], ["not-installed", "failed", true]] as const) {
    const told = mockUpdate(scenario);
    const report = await told.updateReported();
    assert.deepEqual([report?.kind, report?.retry], [kind, retry], scenario);
    assert.equal(await told.updateReported(), null, "once");
    // The check agrees with the report: nothing newer after an update that took.
    assert.equal((await told.updateCheck()).newer, retry, scenario);
  }
});
