import type { ChatView, Section } from "./chat-view";
import type { ChatTurn } from "./agent-chat";

// Only primitive fields cross the detached window's BroadcastChannel.
export type ChatFocus = { label: string; detail: string };

export function chatFocus(view: ChatView, file: string, selection?: string): ChatFocus {
  if (view.section === "design") {
    return { label: [file, selection].filter(Boolean).join(" · ") || "Project", detail: "" };
  }
  const current = view.section === "run" ? view.run : view.results?.run;
  const pair = view.section === "results" && view.results?.compare;
  if (pair) {
    return {
      label: pair.map((r) => r.name || r.test || r.id).join(" vs "),
      detail: pair.map((r) => r.id).join(" vs "),
    };
  }
  const mode = view.section === "run" ? (view.run?.state ?? "setup") : (view.results?.shown ?? "list");
  const range = view.section === "run" ? view.run?.range : view.results?.range;
  const label =
    current?.name ||
    current?.test ||
    current?.id ||
    (mode === "setup" ? "Test setup" : mode === "choosing" ? "Select runs" : "Saved runs");
  return {
    label: [
      label,
      view.section === "run" && (mode !== "setup" || current?.test) ? mode : "",
      range ? range.join("–") + " s" : "",
    ]
      .filter(Boolean)
      .join(" · "),
    detail: current?.id || "",
  };
}

export function progressSummary(turn: Pick<ChatTurn, "activity">, notes: number): string {
  const tools = turn.activity.length;
  const failed = turn.activity.filter((a) => a.status === "failed").length;
  return [
    tools && `${tools} tool call${tools === 1 ? "" : "s"}`,
    notes && `${notes} update${notes === 1 ? "" : "s"}`,
    failed && `${failed} failed`,
  ]
    .filter(Boolean)
    .join(" · ");
}

export type RunEvidence = { kind: "transaction"; name: string } | { kind: "errors"; name?: string };
export type OpenEvidence = (reference: string) => Promise<void>;

// Only Studio navigation, never a generic bridge command or an OS URL.
export function evidenceTarget(
  reference: string,
): { params: Record<string, unknown>; name?: string; dashboard?: RunEvidence } | null {
  if (reference.length > 1024 || !reference.startsWith("studio:")) return null;
  let pieces: string[];
  try {
    pieces = reference.slice(7).split("/").map(decodeURIComponent);
  } catch {
    return null;
  }
  if (!pieces[1]?.trim() || pieces.some((p) => /[\u2028\u2029\x00-\x1f\x7f]/.test(p))) return null;
  const [kind, ...parts] = pieces;
  const value = parts.join("/");
  if (!value) return null;
  if (kind === "file") {
    const [, file, number] = /^(.*?)(?::(\d+))?$/.exec(value)!;
    if (!file || /[:\\]/.test(file) || file.split("/").some((p) => !p || p === "..")) return null;
    if (number && (!Number.isSafeInteger(+number) || +number < 1)) return null;
    return { params: { file, ...(number ? { line: +number } : {}) } };
  }
  if (["flow", "profile", "test", "run"].includes(kind)) return { params: { [kind]: value } };
  if (kind === "transaction" && parts.slice(1).join("/").trim()) {
    return { params: { run: parts[0] }, dashboard: { kind, name: parts.slice(1).join("/") } };
  }
  if (kind === "errors")
    return { params: { run: parts[0] }, dashboard: { kind, name: parts.slice(1).join("/") || undefined } };
  if (kind === "compare" && parts.length === 2 && parts[1].trim()) return { params: { compare: parts } };
  if (kind === "result" && parts.slice(1).join("/").trim() && /^\d{1,9}$/.test(parts[0])) {
    return { params: { result: +parts[0] }, name: parts.slice(1).join("/") };
  }
  return null;
}

/** A Studio reference to a project file the backend reported. On Windows those paths use
 *  backslashes, which evidenceTarget rejects, so link them with forward slashes. */
export function fileReference(file: string): string {
  return "studio:file/" + file.split(/[\\/]/).map(encodeURIComponent).join("/");
}

export async function copyText(button: HTMLButtonElement, text: string) {
  const original = button.textContent;
  button.disabled = true;
  try {
    await navigator.clipboard.writeText(text);
    button.textContent = "Copied";
  } catch {
    button.textContent = "Copy failed";
  }
  setTimeout(() => {
    button.textContent = original;
    button.disabled = false;
  }, 1800);
}
