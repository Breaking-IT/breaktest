// The language service as a module Web Worker: the compiler's work (a type check of a large file
// takes a few hundred milliseconds) stays off the thread the editor types on.
import { createTsService } from "./ts-service.ts";
import { declarations } from "./ts-declarations.ts";
import { createHandler, type Message } from "./ts-handler.ts";

const handle = createHandler(createTsService(declarations));
const scope = self as unknown as { onmessage: ((event: MessageEvent<Message>) => void) | null; postMessage(message: unknown): void };
scope.onmessage = (event) => scope.postMessage(handle(event.data));
scope.postMessage({ id: 0, result: "ready" });
