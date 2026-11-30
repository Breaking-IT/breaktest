// "Save as HTTP flow…": which flows of a validation can be saved, and the events the converter
// (`bt_import::validation::har`) gets for one: the flow's request and transaction samples as the
// engine reported them, and the inputs and pauses the validation kept (`ValidationState.inputs`).
//
// The inputs include `secret` events, which carry real secret values. They are used here, in
// the window of the run, and go no further than the command that writes the HAR (the converter
// replaces every secret by a token): see `lightState`, `lightAction` and `bridgeSamples` in
// validation-state.ts, which keep them out of the detached window and the chat bridge.
import type { ConverterEvent } from "./backend.ts";
import { browserRequest, type ValidationItem } from "./validation-state.ts";

export type SaveableFlow = { id: string; name: string; requests: number };

/** The flows that sent at least one browser request, in the order they ran. A sample without a
 * flow id (a run of one flow) belongs to the flow with the id "". */
export function saveableFlows(samples: ValidationItem[]): SaveableFlow[] {
  const found = new Map<string, SaveableFlow>();
  for (const item of samples) {
    if ("flow" in item || !browserRequest(item)) continue;
    const id = item.flowId ?? "";
    const flow = found.get(id) ?? { id, name: item.flowName ?? (id || "Flow"), requests: 0 };
    flow.requests++;
    found.set(id, flow);
  }
  return [...found.values()];
}

/** Why this validation cannot be saved as an HTTP flow, or "" when it can. The converter needs
 * every input of the run: without a secret's value it would write the secret, as the request
 * sent it, into the HAR and the flow. */
export function exportBlocked(run: { agent: boolean; inputsCut: boolean }): string {
  if (run.agent) return "A validation the chat ran comes without the flow's input data and secrets: validate here to save it as an HTTP flow";
  if (run.inputsCut) return "This validation had more input data, WebSocket messages and server-sent events than are kept, so it cannot be saved as an HTTP flow";
  return "";
}

/** The events for one flow (`flowId`, "" for samples without one): its request and transaction
 * samples, then its kept inputs, pauses, WebSocket frames and server-sent events. What the window added to a sample for its own use
 * (`responseDiff`) and its screenshot (the converter does not read it) are left out; the rest,
 * `requestId`, `redirectedFrom` and `initiator` included, goes as it came. */
export function exportEvents(samples: ValidationItem[], inputs: ConverterEvent[], flowId: string): unknown[] {
  const events: unknown[] = [];
  for (const item of samples) {
    if ("flow" in item || item.kind === "custom" || (item.flowId ?? "") !== flowId) continue;
    const { responseDiff: _diff, screenshot: _shot, ...sample } = item;
    events.push({ ...sample, type: "sample" });
  }
  for (const event of inputs) if ((event.flowId ?? "") === flowId) events.push(event);
  return events;
}
