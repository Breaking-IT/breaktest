/** The browser preview's updates, chosen with `?update=`: `available` (Studio installs it, as
 * on macOS and Linux), `windows` (the install hands over to the Windows setup, which runs after
 * Studio closed), `manual` (a build that cannot install itself: the download page is offered),
 * `latest` (nothing newer), `fails` (the download's checksum does not match) or `offline` (the
 * check fails, which the interface ignores). How a last install ended, as Studio tells it at
 * its start: `updated`, `cancelled` (the UAC prompt declined), `install-failed` (the setup's
 * exit code) and `not-installed` (the setup said it did, but the old version runs). Without the
 * parameter the preview has no updates. */
import { CHANGES_PAGE, DOWNLOAD_PAGE, type UpdateCheck, type UpdateEvent, type UpdateReport } from "./update.ts";

export const UPDATE = new URLSearchParams(globalThis.location?.search ?? "").get("update");

/** The reports of the last install, by scenario (updater.rs's `report` makes them). */
const REPORTS: Record<string, UpdateReport> = {
  updated: { kind: "updated", message: "Updated to 0.2.0.", version: "0.2.0", current: "0.2.0", retry: false, installable: true, reason: null },
  cancelled: { kind: "cancelled", message: "The update to 0.2.0 was cancelled: the administrator prompt was declined.", version: "0.2.0", current: "0.1.0", retry: true, installable: true, reason: null },
  "install-failed": { kind: "failed", message: "The update to 0.2.0 failed: the setup ended with exit code 5.", version: "0.2.0", current: "0.1.0", retry: true, installable: true, reason: null },
  "not-installed": { kind: "failed", message: "The update to 0.2.0 failed: its installer finished, but Studio is still 0.1.0.", version: "0.2.0", current: "0.1.0", retry: true, installable: true, reason: null },
};

export function mockUpdate(scenario: string) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let finish: ((event: UpdateEvent) => void) | null = null;
  let report: UpdateReport | null = REPORTS[scenario] ?? null;
  const total = 98_400_000;
  return {
    updateCheck: async (): Promise<UpdateCheck> => {
      if (scenario === "offline") throw new Error("cannot read https://breaktest.io/downloads/latest.txt: offline");
      const newer = scenario !== "latest" && scenario !== "updated";
      const current = scenario === "updated" ? "0.2.0" : "0.1.0";
      return { current, latest: newer ? "0.2.0" : current, newer, installable: scenario !== "manual", reason: scenario === "manual" ? "this is a development build of Studio" : null };
    },
    updateInstall: async (_version: string, onEvent: (event: UpdateEvent) => void) => {
      if (finish) throw new Error("an update is already being installed");
      finish = onEvent;
      let done = 0;
      const step = () => {
        if (!finish) return;
        done = Math.min(total, done + 7_300_000);
        finish({ type: "progress", phase: "download", done, total });
        if (done < total) { timer = setTimeout(step, 150); return; }
        const ended = finish;
        if (scenario === "fails") {
          finish = null;
          ended({ type: "done", ok: false, cancelled: false, error: "the download of BreakTest-0.2.0-macos-universal.pkg is not the published file (SHA-256 0f3a…, expected 9c1d…)" });
          return;
        }
        ended({ type: "progress", phase: "install" });
        const windows = scenario === "windows";
        timer = setTimeout(() => { finish = null; ended({ type: "done", ok: true, cancelled: false, restarting: true, handedOff: windows }); }, windows ? 600 : 2500);
      };
      timer = setTimeout(step, 150);
    },
    updateInstallCancel: async () => {
      clearTimeout(timer);
      const ended = finish;
      finish = null;
      ended?.({ type: "done", ok: false, cancelled: true });
    },
    updateOpenPage: async (page: "download" | "changes") => { globalThis.open?.(page === "download" ? DOWNLOAD_PAGE : CHANGES_PAGE, "_blank"); },
    updateReported: async (): Promise<UpdateReport | null> => { const told = report; report = null; return told; },
  };
}
