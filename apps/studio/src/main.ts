import { mount } from "svelte";
import "./app.css";
import AwsSetupGuide from "./lib/AwsSetupGuide.svelte";
import App from "./App.svelte";
import ChatWindow from "./lib/ChatWindow.svelte";
import ValidationWindow from "./lib/ValidationWindow.svelte";
import { isValidationWindow } from "./lib/validation-link";

// Tells the desktop shell what the interface is doing, when there is one.
function note(message: string) {
  const tauri = (window as unknown as { __TAURI_INTERNALS__?: { invoke(command: string, args: unknown): Promise<unknown> } }).__TAURI_INTERNALS__;
  tauri?.invoke("note", { message }).catch(() => {});
}

note("script started");

let mounted = false;

// Every failure in the interface is noted. One before the interface is up is shown, never left as
// a blank window. One after it is up leaves the interface working: the released app only notes
// it, a development build also shows it. The box can be closed.
function report(problem: unknown) {
  const text = problem instanceof Error ? `${problem.message}\n\n${problem.stack ?? ""}` : String(problem);
  note(`error: ${text}`);
  if (mounted && !import.meta.env.DEV) return;
  const box = document.createElement("pre");
  box.textContent = `BreakTest Studio could not continue:\n\n${text}`;
  box.style.cssText = "position:fixed;inset:auto 12px 12px 12px;max-height:45vh;overflow:auto;margin:0;padding:12px 36px 12px 12px;z-index:99;background:#3b1212;color:#ffd7d7;border-radius:8px;font:12px/1.5 ui-monospace,Menlo,monospace;white-space:pre-wrap;user-select:text";
  const close = document.createElement("button");
  close.textContent = "×";
  close.title = "Close";
  close.setAttribute("aria-label", "Close");
  close.style.cssText = "position:absolute;top:6px;right:8px;border:0;background:none;color:inherit;font:18px/1 system-ui,sans-serif;cursor:pointer;padding:4px";
  close.addEventListener("click", () => box.remove());
  box.append(close);
  document.body.append(box);
}

// The browser reports a ResizeObserver whose callback changed the layout again (Monaco's and the
// panes' observers do, while resizing) as an error with no `error` object. It is a warning: the
// remaining notifications arrive on the next frame, so nothing is lost and nothing stops.
const resizeObserverLoop = /^ResizeObserver loop (completed with undelivered notifications|limit exceeded)/;

window.addEventListener("error", (event) => {
  if (!event.error && resizeObserverLoop.test(event.message)) return;
  report(event.error ?? event.message);
});
window.addEventListener("unhandledrejection", (event) => report(event.reason));

let app: unknown;
try {
  const chat = "__BT_CHAT__" in window;
  const detached = isValidationWindow();
  app = mount("__BT_AWS_GUIDE__" in window ? AwsSetupGuide : chat ? ChatWindow : detached ? ValidationWindow : App, { target: document.getElementById("app")! });
  mounted = true;
  note(chat ? "chat window mounted" : detached ? "validation window mounted" : "mounted");
} catch (problem) {
  report(problem);
}

export default app;
