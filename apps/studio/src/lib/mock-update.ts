/** The browser preview's updates, chosen with `?update=`: `available` (Studio installs it),
 * `manual` (a build that cannot install itself: the download page is offered), `latest`
 * (nothing newer), `fails` (the download's checksum does not match) or `offline` (the check
 * fails, which the interface ignores). Without the parameter the preview has no updates. */
import type { UpdateCheck, UpdateEvent } from "./update.ts";

export const UPDATE = new URLSearchParams(globalThis.location?.search ?? "").get("update");

export function mockUpdate(scenario: string) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let finish: ((event: UpdateEvent) => void) | null = null;
  const total = 98_400_000;
  return {
    updateCheck: async (): Promise<UpdateCheck> => {
      if (scenario === "offline") throw new Error("cannot read https://breaktest.io/version.txt: offline");
      const newer = scenario !== "latest";
      return { current: "0.1.0", latest: newer ? "0.2.0" : "0.1.0", newer, installable: scenario !== "manual", reason: scenario === "manual" ? "this is a development build of Studio" : null };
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
        timer = setTimeout(() => { finish = null; ended({ type: "done", ok: true, cancelled: false, restarting: true }); }, 2500);
      };
      timer = setTimeout(step, 150);
    },
    updateInstallCancel: async () => {
      clearTimeout(timer);
      const ended = finish;
      finish = null;
      ended?.({ type: "done", ok: false, cancelled: true });
    },
    updateOpenPage: async (page: "download" | "changes") => { globalThis.open?.(page === "download" ? "https://breaktest.io/download" : "https://breaktest.io/changes", "_blank"); },
  };
}
