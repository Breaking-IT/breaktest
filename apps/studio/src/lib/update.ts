/** Studio's own updates: when to ask breaktest.io for the latest version, the offer shown once
 * per version, the footer's button while one is known, the install's progress
 * (`update_install` in the desktop shell's updater.rs) and, at the next start, how it ended
 * (`update_reported`). */

/** What a check says. `installable`: Studio installs it itself; otherwise `reason` says why not
 * (a build from the sources, a copy outside /Applications, ...) and the download page is offered. */
export type UpdateCheck = { current: string; latest: string; newer: boolean; installable: boolean; reason?: string | null };
/** An install's progress: the download (bytes), then the installer, then how it ended.
 * `handedOff` (Windows): the setup only starts once Studio has closed, so how it went is told
 * at the next start, not here. */
export type UpdateEvent =
  | { type: "progress"; phase: "download"; done: number; total: number }
  | { type: "progress"; phase: "install" }
  | { type: "done"; ok: boolean; cancelled?: boolean; restarting?: boolean; handedOff?: boolean; error?: string | null };
/** How the last install ended, told once when Studio starts (updater.rs's `Report`):
 * `message` says it; `retry` when `version` is still newer than the `current` one. */
export type UpdateReport = {
  kind: "updated" | "cancelled" | "failed";
  message: string;
  version?: string | null;
  current: string;
  retry: boolean;
  installable: boolean;
  reason?: string | null;
};

/** The first check after Studio starts, and the time between checks. */
export const FIRST_CHECK_MS = 1_000;
export const CHECK_EVERY_MS = 4 * 60 * 60 * 1000;
/** The preference (on unless set to "0") and the version last offered. */
export const AUTO_KEY = "bt-update-auto";
export const OFFERED_KEY = "bt-update-offered";
export const DOWNLOAD_PAGE = "https://breaktest.io/download";
export const CHANGES_PAGE = "https://github.com/Breaking-IT/breaktest/releases";

type Store = Pick<Storage, "getItem" | "setItem">;
export const automatic = (store: Store) => store.getItem(AUTO_KEY) !== "0";
export const setAutomatic = (store: Store, on: boolean) => store.setItem(AUTO_KEY, on ? "1" : "0");

/** Whether a window that is focused again checks: when the last check is older than the interval
 * (a computer that slept missed its timer). */
export const dueOnFocus = (checkedAt: number | null, now: number) => checkedAt === null || now - checkedAt >= CHECK_EVERY_MS;

/** Whether a check shows the offer by itself: once per version, remembered in `store`. */
export function offerOnce(check: UpdateCheck, store: Store): boolean {
  if (!check.newer || store.getItem(OFFERED_KEY) === check.latest) return false;
  store.setItem(OFFERED_KEY, check.latest);
  return true;
}

/** `starting`: the Windows setup starts once Studio has closed. `reported`: how the last install
 * ended, at the start. */
export type UpdatePhase = "offer" | "downloading" | "installing" | "failed" | "restarting" | "starting" | "reported";
export type UpdateState = {
  /** The last check that answered. */
  check: UpdateCheck | null;
  /** The dialog is open. */
  open: boolean;
  phase: UpdatePhase;
  done: number;
  total: number;
  error: string | null;
  /** How the last install ended, while the dialog says so. */
  report: UpdateReport | null;
};
export const initial = (): UpdateState => ({ check: null, open: false, phase: "offer", done: 0, total: 0, error: null, report: null });

export type UpdateAction =
  /** A check answered; `offer`: show the dialog (offerOnce). */
  | { type: "checked"; check: UpdateCheck; offer: boolean }
  /** The footer's button, or the settings' Install. */
  | { type: "open" }
  /** Later, or Escape. */
  | { type: "close" }
  | { type: "install" }
  /** Install could not start (the project could not be saved first, or the shell refused). */
  | { type: "refused"; error: string }
  /** How the last install ended (`update_reported` at the start). */
  | { type: "reported"; report: UpdateReport }
  | UpdateEvent;

/** Downloading, installing, restarting or handing over to the setup: the dialog stays and
 * nothing else starts. */
export const busy = (state: UpdateState) => state.phase === "downloading" || state.phase === "installing" || state.phase === "restarting" || state.phase === "starting";
/** Studio is about to close. */
const closing = (state: UpdateState) => state.phase === "restarting" || state.phase === "starting";

export function reduce(state: UpdateState, action: UpdateAction): UpdateState {
  switch (action.type) {
    case "checked":
      if (busy(state)) return { ...state, check: action.check };
      return { ...state, check: action.check, open: state.open || (action.offer && action.check.newer) };
    case "open":
      if (!state.check?.newer) return state;
      return busy(state) ? { ...state, open: true } : { ...state, open: true, phase: state.phase === "failed" ? "failed" : "offer", report: null };
    case "close":
      return busy(state) ? state : { ...state, open: false, phase: "offer", error: null, report: null };
    case "install":
      if (busy(state) || !state.check?.newer) return state;
      return { ...state, open: true, phase: "downloading", done: 0, total: 0, error: null, report: null };
    case "refused":
      return closing(state) ? state : { ...state, open: true, phase: "failed", error: action.error };
    case "reported": {
      if (busy(state)) return state;
      const { report } = action;
      // Trying again needs the version as a check gives it; a check made since wins.
      const check = report.retry && report.version && !state.check
        ? { current: report.current, latest: report.version, newer: true, installable: report.installable, reason: report.reason ?? null }
        : state.check;
      return { ...state, check, open: true, phase: "reported", report, error: null };
    }
    case "progress":
      if (state.phase !== "downloading" && state.phase !== "installing") return state;
      return action.phase === "download" ? { ...state, phase: "downloading", done: action.done, total: action.total } : { ...state, phase: "installing" };
    case "done":
      if (state.phase !== "downloading" && state.phase !== "installing") return state;
      if (action.ok) return { ...state, phase: action.handedOff ? "starting" : "restarting", error: null };
      if (action.cancelled) return { ...state, phase: "offer", done: 0, total: 0, error: null };
      return { ...state, phase: "failed", error: action.error || "The update could not be installed." };
  }
}

/** The footer's button while a newer version is known, else nothing. */
export const footerLabel = (state: UpdateState) => state.check?.newer ? `Update to ${state.check.latest}` : "";

/** The offer's title. */
export const headline = (check: UpdateCheck) => `BreakTest ${check.latest} is available (you have ${check.current})`;

/** The title of the last install's report. */
export const reportTitle = (report: UpdateReport) =>
  report.kind === "updated" ? "BreakTest Studio was updated" : report.kind === "cancelled" ? "Update cancelled" : "Update failed";

/** The dialog's title in each phase. Only an installer that finished is "Installed": on Windows
 * the setup has not run yet when Studio closes. */
export function dialogTitle(state: UpdateState): string {
  if (state.phase === "reported" && state.report) return reportTitle(state.report);
  const latest = state.check?.latest ?? "";
  if (state.phase === "restarting") return `Installed BreakTest ${latest}`;
  if (state.phase === "starting") return `Updating to BreakTest ${latest}`;
  return state.check ? headline(state.check) : "BreakTest updates";
}

/** While the installer runs: macOS and Linux wait for it (and the password); on Windows only
 * the setup's start is prepared, as it runs after Studio has closed. */
export const installingText = (windows: boolean) => windows ? "Starting the installer…" : "Installing… (enter your password when asked)";
/** Windows, once the setup is handed over. */
export const STARTING_TEXT = "Starting the installer… Studio will close and reopen. Windows asks for permission first; when Studio is back it says how the update went.";

/** What a check from the settings says. */
export const checkMessage = (check: UpdateCheck) => check.newer ? headline(check) : `You have the latest version ${check.current}`;

const megabytes = (bytes: number) => (bytes / 1_000_000).toFixed(1);
/** The download under way: `12.3 MB of 98.0 MB`. */
export const downloaded = (done: number, total: number) => total > 0 ? `${megabytes(done)} MB of ${megabytes(total)} MB` : `${megabytes(done)} MB`;

/** Why Install waits: Studio restarts to install, which would stop a run. */
export const blocker = (running: boolean, machines = false) => running ? "A run is in progress: Studio restarts to install, so wait until it ends or stop it."
  : machines ? "EC2 machines from this session are still running: Studio restarts to install and could no longer terminate them. Terminate them first." : "";

/** What Install does with unsaved changes first. */
export const unsavedNote = (dirty: boolean) => dirty ? "Your unsaved changes are saved first." : "";
