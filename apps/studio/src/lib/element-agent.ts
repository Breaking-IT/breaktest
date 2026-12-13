import { sourceRevision, type TypeScriptNode } from "./typescript-plan.ts";
import type { ValidationItem } from "./validation-state.ts";
import { lastSampleFor } from "./rule-preview.ts";

export function askShortcut(event: KeyboardEvent) {
  return (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
    !event.isComposing && !event.defaultPrevented && event.key.toLowerCase() === "j";
}

// Native controls, labels and Studio's custom dropdowns expose their displayed
// values differently. Ignore hidden sizing text and password inputs.
export function inspectorField(target: EventTarget | null): string {
  if (!(target instanceof Element)) return "";
  const control = target.closest<HTMLElement>('input,textarea,select,[role="combobox"]')
    ?? target.closest("label")?.querySelector<HTMLElement>('input,textarea,select,[role="combobox"]');
  if (!control) return "";
  const label = control.closest("label");
  const name = control.getAttribute("aria-label") || label?.querySelector("span")?.innerText
    || label?.innerText.trim() || control.getAttribute("placeholder") || "Field";
  const value = control instanceof HTMLInputElement
    ? ["password", "file"].includes(control.type) ? "[hidden]"
      : ["checkbox", "radio"].includes(control.type) ? String(control.checked) : control.value
    : control instanceof HTMLTextAreaElement ? control.value
    : control instanceof HTMLSelectElement ? control.selectedOptions[0]?.text
    : control.querySelector<HTMLElement>(".value")?.innerText;
  return name.trim() + (value == null ? "" : " = " + value);
}

const limit = (s: string, n: number) => s.length > n ? s.slice(0, n) + "… [truncated]" : s;

export function elementReference(node: TypeScriptNode, file: string, text: string, trail: string,
  field: string, samples: readonly ValidationItem[]) {
  const { start, end, revision } = node.source;
  if (revision !== sourceRevision(text) || start < 0 || end <= start || end > text.length)
    throw new Error("The element changed. Select it again to refresh the source.");
  const code = text.slice(start, end);
  const last = node.line + (code.match(/\r\n?|\n/g)?.length ?? 0);
  const location = file + ":" + node.line + (last === node.line ? "" : "-" + last);
  const lines = [
    "Element: " + limit(node.kind + " · " + node.label, 320),
    trail && "Parent: " + limit(trail, 400),
    field && "Field: " + limit(field, 800),
  ];
  if (node.kind === "request" && samples.length) {
    const bytes = (at: number) => new TextEncoder().encode(text.slice(0, at)).length;
    // Byte offsets identify a call only within its module.
    const sample = node.rec
      ? lastSampleFor(samples, { id: node.rec })
      : lastSampleFor(samples.filter(item => "sourcePath" in item && item.sourcePath?.[1] === file),
          { span: { start: bytes(start), end: bytes(end) } });
    if (sample) lines.push("Last validation: HTTP " + sample.status + " · " + sample.ms + " ms");
  }
  lines.push("Source: " + limit(location, 600), limit(code, 5600));
  return { location, context: lines.filter(Boolean).join("\n") };
}
