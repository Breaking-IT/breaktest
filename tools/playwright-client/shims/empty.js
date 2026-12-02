// Stub for the Node builtins the client imports. It reaches them only for what bt's flows do not
// use (local file paths, streams, the inspector, Node's `util.inspect`); those fail here.
const fail = name => () => { throw new Error('Node API not available in bare isolate: ' + name); };
export class Readable { constructor() { fail('stream.Readable')(); } }
export class Writable { constructor() { fail('stream.Writable')(); } }
// `events`: the client's own emitter reads the default listener limit from Node's.
export class EventEmitter { static defaultMaxListeners = 10; }
// `util`: no `inspect.custom`, so no Node inspection hooks are installed.
export const inspect = {};
// `inspector`: no debugger attached.
export const url = () => undefined;
export default {};
