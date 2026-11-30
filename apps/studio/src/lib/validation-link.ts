// The wire between the main window and the detached validation window (validation-state.ts
// says what goes over it). In the desktop app these are Tauri events; in a plain browser, for
// interface work, a BroadcastChannel between two tabs of the preview.

import type { DetailsMessage, PickMessage, ReplyMessage, SearchMessage, StateMessage, WireCommand } from "./validation-state.ts";

/** What the main window sends: the state, its answers to `edit`, `details` and `search`, and a
 * result to select. */
export type MainMessage = StateMessage | ReplyMessage | DetailsMessage | PickMessage | SearchMessage;

const STATE_EVENT = "bt-validation-state";
const COMMAND_EVENT = "bt-validation-command";
/** Sent by the desktop shell to the main window when the detached window was closed. */
const CLOSED_EVENT = "bt-validation-closed";
export const WINDOW_LABEL = "validation";

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
const query = () => new URLSearchParams(globalThis.location?.search ?? "");

/** Whether this page is the detached validation window, not the Studio itself. */
export function isValidationWindow(): boolean {
  if (inTauri) {
    const internals = (window as unknown as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } }).__TAURI_INTERNALS__;
    return internals?.metadata?.currentWindow?.label === WINDOW_LABEL;
  }
  return query().get("window") === WINDOW_LABEL;
}

/** The validation window detaches in the desktop app; the browser preview does it only when
 * asked with `?detach` (a second tab), to work on the two windows without the app. */
export const canDetach = inTauri || query().has("detach");

export type Link<Out> = {
  /** Resolves once the message has left this window. */
  send(message: Out): Promise<void>;
  /** Stops listening. */
  close(): void;
};

type Wire = { post(event: string, payload: unknown): Promise<void>; on(event: string, handler: (payload: unknown) => void): Promise<() => void> };

async function wire(): Promise<Wire> {
  if (inTauri) {
    const { emit, listen } = await import("@tauri-apps/api/event");
    return {
      post: (event, payload) => emit(event, payload).catch(() => {}),
      on: (event, handler) => listen<unknown>(event, (e) => handler(e.payload)),
    };
  }
  const channel = new BroadcastChannel("bt-validation");
  const handlers = new Set<(message: { event: string; payload: unknown }) => void>();
  channel.onmessage = (e) => handlers.forEach((handler) => handler(e.data));
  return {
    post: async (event, payload) => channel.postMessage({ event, payload }),
    on: async (event, handler) => {
      const entry = (message: { event: string; payload: unknown }) => { if (message?.event === event) handler(message.payload); };
      handlers.add(entry);
      return () => handlers.delete(entry);
    },
  };
}

/** The main window's end: sends state, hears commands and that the window was closed. */
export async function mainLink(onCommand: (command: unknown) => void, onClosed: () => void): Promise<Link<MainMessage>> {
  const { post, on } = await wire();
  const off = [await on(COMMAND_EVENT, onCommand), await on(CLOSED_EVENT, onClosed)];
  return { send: (message) => post(STATE_EVENT, message), close: () => off.forEach((stop) => stop()) };
}

/** The detached window's end: sends commands, hears state. */
export async function replicaLink(onState: (message: unknown) => void): Promise<Link<WireCommand>> {
  const { post, on } = await wire();
  const off = await on(STATE_EVENT, onState);
  return { send: (command) => post(COMMAND_EVENT, command), close: off };
}

async function shell(command: string, args?: Record<string, unknown>): Promise<void> {
  if (!inTauri) return;
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke(command, args);
}

/** Opens the detached window, or brings it to the front when it is there. */
export async function openValidationWindow(title: string): Promise<void> {
  if (inTauri) return shell("validation_window", { title });
  globalThis.open(`${location.pathname}?window=${WINDOW_LABEL}`, "bt-validation", "width=1200,height=800");
}
export const closeValidationWindow = () => shell("validation_window_close");
export const titleValidationWindow = (title: string) => shell("validation_window_title", { title });
/** Brings the Studio's main window to the front. */
export const focusMainWindow = () => shell("focus_main");
/** In the preview a tab closes itself; the desktop shell closes its window. */
export function closeSelf(): void {
  if (!inTauri) globalThis.close();
}
