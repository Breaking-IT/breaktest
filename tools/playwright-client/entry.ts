// The Playwright client as bt's browser flows load it: Playwright's own `Connection` on a
// platform that needs no Node API. bt's glue (crates/bt-engine/src/script/browser.js) is its
// only user; it carries the messages over the user's WebSocket.
import { Connection } from '@pwcore/client/connection';
import { emptyPlatform } from '@pwcore/client/platform';
import { Frame } from '@pwcore/client/frame';
import { ElementHandle } from '@pwcore/client/elementHandle';

import type { Platform } from '@pwcore/client/platform';

const hex = (bytes: Uint8Array) => Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');

const platform: Platform = {
  ...emptyPlatform,
  name: 'web',
  boxedStackPrefixes: () => [],
  createGuid: () => hex(crypto.getRandomValues(new Uint8Array(16))),
  calculateSha1: async (text: string) => hex(new Uint8Array(await crypto.subtle.digest('SHA-1', new TextEncoder().encode(text)))),
  isLogEnabled: () => false,
  log: () => {},
  showInternalStackFrames: () => false,
};

export const createConnection = () => new Connection(platform);
// The classes the glue adapts: file uploads become buffer payloads.
export const classes = { Frame, ElementHandle };
export { Buffer };
