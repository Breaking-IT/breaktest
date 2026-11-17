// The messages between the editor and the language service, and the handler that answers them.
// The worker (ts-worker.ts), the main-thread fallback (ts-main.ts) and the tests all use this one.
import type { HiddenId } from "./request-ids.ts";
import type { Definition, Completions, Details, Edit, Hover, Problem, Signature, TsService } from "./ts-service.ts";

export type Request =
  | { op: "files"; files: Record<string, string>; keep?: string[] }
  | { op: "edit"; file: string; edits: Edit[] }
  | { op: "complete"; file: string; pos: number; explicit: boolean; trigger?: string }
  | { op: "details"; file: string; pos: number; name: string; source?: string; data?: unknown }
  | { op: "csvFiles" }
  | { op: "ids"; file: string }
  | { op: "definition"; file: string; pos: number }
  | { op: "hover"; file: string; pos: number }
  | { op: "diagnostics"; file: string }
  | { op: "signature"; file: string; pos: number; retrigger?: boolean };

export type Message = Request & { id: number };
export type Reply = { id: number; result?: unknown; error?: string };

/** What each operation answers; `edit` says whether the service knew the file. */
export type Results = {
  files: true; edit: boolean; complete: Completions | null; details: Details | null;
  csvFiles: string[]; ids: HiddenId[]; definition: Definition; hover: Hover | null; diagnostics: Problem[]; signature: Signature | null;
};

export function createHandler(service: TsService): (message: Message) => Reply {
  return ({ id, ...request }) => {
    try {
      switch (request.op) {
        case "files":
          for (const [file, text] of Object.entries(request.files)) service.setFile(file, text);
          if (request.keep) service.retain(request.keep);
          return { id, result: true };
        case "edit": return { id, result: service.edit(request.file, request.edits) };
        case "complete": return { id, result: service.complete(request.file, request.pos, request.explicit, request.trigger) };
        case "details": return { id, result: service.details(request.file, request.pos, request.name, request.source, request.data) };
        case "csvFiles": return { id, result: service.csvFiles() };
        case "ids": return { id, result: service.ids(request.file) };
        case "definition": return { id, result: service.definition(request.file, request.pos) };
        case "hover": return { id, result: service.hover(request.file, request.pos) };
        case "diagnostics": return { id, result: service.diagnostics(request.file) };
        case "signature": return { id, result: service.signature(request.file, request.pos, request.retrigger) };
      }
    } catch (error) {
      return { id, error: String(error) };
    }
  };
}
