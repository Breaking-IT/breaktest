// The fallback when a Web Worker cannot be started (a webview that blocks module workers): the
// same service on the main thread, loaded on first use, its answers delivered a tick later.
import { createTsService } from "./ts-service.ts";
import { declarations } from "./ts-declarations.ts";
import { createHandler } from "./ts-handler.ts";
import type { Transport } from "./ts-client.ts";

export function mainThreadTransport(): Transport {
  const handle = createHandler(createTsService(declarations));
  const transport: Transport = {
    onmessage: () => {},
    onerror: () => {},
    post: (message) => { setTimeout(() => transport.onmessage(handle(message)), 0); },
    terminate: () => {},
  };
  return transport;
}
