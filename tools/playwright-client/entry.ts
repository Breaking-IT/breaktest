// The Playwright client as bt's browser flows load it: Playwright's own `Connection`, with the
// Node modules it imports replaced by shims (see `shims/` and the aliases in build.sh). bt's glue
// (crates/bt-engine/src/script/browser.js) is its only user; it carries the messages over the
// user's WebSocket.
import { Connection } from '@pwcore/client/connection';
import { Frame } from '@pwcore/client/frame';
import { ElementHandle } from '@pwcore/client/elementHandle';

export const createConnection = () => new Connection();
// The classes the glue adapts: file uploads become buffer payloads.
export const classes = { Frame, ElementHandle };
export { Buffer };
export { urlMatches } from '@isomorphic/urlMatch';
