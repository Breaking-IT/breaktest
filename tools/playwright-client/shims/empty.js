// Stub for Node builtins imported by (non-essential) client files. Nothing here is usable.
const fail = name => () => { throw new Error('Node API not available in bare isolate: ' + name); };
export class Readable { constructor() { fail('stream.Readable')(); } }
export class Writable { constructor() { fail('stream.Writable')(); } }
export class EventEmitter {}
export default {};
