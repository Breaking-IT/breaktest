// The Node-backed modules of Playwright's `packages/utils` the client imports (`@utils/crypto`,
// `@utils/debugLogger`, `@utils/zones`), as a bare V8 isolate can have them.

const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');

// @utils/crypto
export const createGuid = () => hex(crypto.getRandomValues(new Uint8Array(16)));

// @utils/debugLogger: Playwright's DEBUG=pw:* logging is off.
export const debugLogger = { log() {}, isEnabled: () => false };

// @utils/zones: Node's AsyncLocalStorage has no counterpart in the isolate, so there is no
// current zone. Each API call reports itself, as with the client's empty platform before 1.59.
class Zone {
  with() { return this; }
  without() { return this; }
  run(func) { return func(); }
  data() { return undefined; }
}
export const emptyZone = new Zone();
export const currentZone = () => emptyZone;
