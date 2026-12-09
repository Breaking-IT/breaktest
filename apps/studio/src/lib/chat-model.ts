// The model (and for Codex the reasoning effort) the chat asks each CLI to use. The choice is a
// preference of this machine, as the chat's agent is, so it lives in localStorage per agent;
// none (Default) passes no flag and the CLI decides. chat_models.rs lists what each CLI offers.
import type { DropdownOption } from "./dropdown";

export type ModelChoice = { model?: string; effort?: string; maxSteps?: number };
export type ModelStatus = "loaded" | "cache" | "configured" | "failed" | "none";
export type ModelCatalog = { models: { id: string; label?: string }[]; default?: string; status: ModelStatus; efforts?: string[] };

const KEY = "bt-chat-models";
/** Where a chat's tool access for each agent is remembered on this machine. */
export const fullAccessKey = (path: string, chat: string, agent: string) => `bt-${agent}-full-access:${JSON.stringify([path, chat])}`;
/** Dropdown values that are actions, not models (a model name has no spaces). */
export const OTHER = " other";
export const REFRESH = " refresh";
/** The effort Studio gives Codex when none is chosen (chat_models.rs `CODEX_DEFAULT_EFFORT`). */
export const CODEX_DEFAULT_EFFORT = "low";

/** Whether `id` may be passed as a model, as chat_models.rs `valid_model` checks it. */
export function validModel(id: string): boolean {
  return id.length >= 1 && id.length <= 200 && !id.startsWith("-") && /^[A-Za-z0-9._\-/:@+[\]=,~#]+$/.test(id);
}
export function validEffort(effort: string): boolean {
  return /^[a-z]{1,16}$/.test(effort);
}

export function validMaxSteps(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffffffff;
}

function readAll(storage: Pick<Storage, "getItem">): Record<string, ModelChoice> {
  try {
    const saved: unknown = JSON.parse(storage.getItem(KEY) ?? "{}");
    return saved && typeof saved === "object" && !Array.isArray(saved) ? saved as Record<string, ModelChoice> : {};
  } catch { return {}; }
}

/** The choice stored for `agent`; anything not of a valid shape counts as Default. */
export function readChoice(storage: Pick<Storage, "getItem">, agent: string): ModelChoice {
  const saved = readAll(storage)[agent];
  const choice: ModelChoice = {};
  if (typeof saved?.model === "string" && validModel(saved.model) && agent !== "antigravity") choice.model = saved.model;
  if (typeof saved?.effort === "string" && validEffort(saved.effort) && agent === "codex") choice.effort = saved.effort;
  if (agent === "opencode" && validMaxSteps(saved?.maxSteps)) choice.maxSteps = saved.maxSteps;
  return choice;
}

/** Stores `choice` for `agent`; an empty choice removes the entry. */
export function storeChoice(storage: Pick<Storage, "getItem" | "setItem">, agent: string, choice: ModelChoice): void {
  const all = readAll(storage);
  const kept: ModelChoice = {};
  if (choice.model) kept.model = choice.model;
  if (choice.effort) kept.effort = choice.effort;
  if (agent === "opencode" && validMaxSteps(choice.maxSteps)) kept.maxSteps = choice.maxSteps;
  if (kept.model || kept.effort || kept.maxSteps) all[agent] = kept; else delete all[agent];
  try { storage.setItem(KEY, JSON.stringify(all)); } catch { /* Kept for this session only. */ }
}

/** The arguments agent_send and translate_script take for the choice. */
export function choiceArguments(choice: ModelChoice): { model: string | null; effort: string | null } {
  return { model: choice.model ?? null, effort: choice.effort ?? null };
}

/** The model list of the dropdown: Default, the CLI's models (the chosen one too when the list
 * does not have it), then Other… and Refresh list. Antigravity offers Default only. */
export function modelOptions(agent: string, catalog: ModelCatalog | null, choice: ModelChoice): DropdownOption[] {
  const options: DropdownOption[] = [{ value: "", label: "Default", hint: catalog?.default ? `${catalog.default}, as configured` : "the CLI decides" }];
  if (agent === "antigravity") return options;
  for (const model of catalog?.models ?? []) options.push({ value: model.id, label: model.id, hint: model.label });
  if (choice.model && !options.some((o) => o.value === choice.model)) options.push({ value: choice.model, label: choice.model, hint: "entered" });
  options.push({ value: OTHER, label: "Other…" }, { value: REFRESH, label: catalog ? "Refresh list" : "Loading list…", disabled: !catalog });
  return options;
}

/** Codex's efforts: Default (what Studio passes without a choice), then those the CLI names. */
export function effortOptions(catalog: ModelCatalog | null, choice: ModelChoice): DropdownOption[] {
  const efforts = catalog?.efforts?.length ? catalog.efforts : ["low", "medium", "high"];
  const options: DropdownOption[] = [{ value: "", label: `Default (${CODEX_DEFAULT_EFFORT})` }, ...efforts.map((e) => ({ value: e, label: e }))];
  if (choice.effort && !efforts.includes(choice.effort)) options.push({ value: choice.effort, label: choice.effort });
  return options;
}

/** One line under the dropdown when the list is missing or partial; empty when it loaded. */
export function catalogHint(agent: string, catalog: ModelCatalog | null): string {
  if (agent === "antigravity") return "Antigravity CLI has no model option: it uses its own setting.";
  if (!catalog) return "";
  switch (catalog.status) {
    case "failed": return "The model list could not be loaded; choose Default or enter one with Other…";
    case "none": return "This CLI offers no model list; choose Default or enter one with Other…";
    case "configured": return agent === "claude" ? "" : "Only the configured model is known; enter another with Other…";
    default: return "";
  }
}
