'use strict';
// bt's browser launcher: one Node process, one Playwright browser server. bt runs it with
// `node -e <this file> <config>`, config being JSON:
//   {"package": <playwright-core dir>, "headed": bool, "host": "127.0.0.1", "port": 0, "parent": <bt's pid>,
//    "args": [<browser command-line switches>]}
//
// It prints one JSON line on stdout: {"endpoint": "ws://…"} once the browser is up, or
// {"error": "…"} when it cannot start (then exits 1). Should the browser close by itself
// later, it prints {"closed": "…"} and exits 2. It closes the browser and exits when its stdin
// closes (bt has gone or is done), on SIGINT, SIGTERM or SIGHUP, and when bt's process is gone.
// On Unix it ends that way with SIGKILL, right after printing {"exiting": <exit code>}: the code
// the kill stands for.
const config = JSON.parse(process.argv[process.argv.length - 1]);
const say = (message, then) => process.stdout.write(JSON.stringify(message) + '\n', then);
const plain = (error) => String((error && error.message) || error).replace(/\x1b\[[0-9;]*m/g, '');

let server = null;
let closing = false;
function shutdown(code) {
  if (closing) return;
  closing = true;
  // A browser that does not close in time is killed.
  setTimeout(() => {
    try { if (server) server.kill(); } catch {}
    process.exit(code);
  }, 5000);
  // Without a server yet, Playwright's exit handler kills a browser it is starting.
  if (!server) return process.exit(code);
  server.close().catch(() => {}).then(() => closed(code));
}

// The browser is closed and its profile folder removed: nothing is left to do or flush. Node's
// own exit would still wait for its background threads, which on a busy machine took seconds
// (1 to 12 s with the real-browser tests running in parallel, against milliseconds alone), and
// bt waits for the launcher to exit. On Unix it ends at once instead, with SIGKILL, after telling
// bt the exit code that kill stands for. bt takes a SIGKILL after that line as an exit with that
// code; a SIGKILL without it stays a kill.
function closed(code) {
  if (process.platform === 'win32') return process.exit(code);
  // Called once the line is written, or could not be (bt is gone): Node calls it before it
  // raises the write's error.
  say({ exiting: code }, () => process.kill(process.pid, 'SIGKILL'));
}

process.stdin.on('end', () => shutdown(0));
process.stdin.on('error', () => shutdown(0));
process.stdin.resume();
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) process.on(signal, () => shutdown(0));
// The last layer: bt is gone without its stdin closing on us (reparented, or the pid is free).
setInterval(() => {
  let gone = process.platform !== 'win32' && process.ppid !== config.parent;
  try { process.kill(config.parent, 0); } catch (error) { gone = gone || error.code === 'ESRCH'; }
  if (gone) shutdown(0);
}, 1000);

// Playwright 1.65.1 copies the first message of every Chromium pipe chunk
// through Buffer.concat, even when it arrived whole. Decode complete messages
// in place. Keep one immediate per message so microtasks still run between them.
function decodeWholeMessages(pipe) {
  const dispatch = pipe._dispatch;
  if (typeof dispatch !== 'function' || !Array.isArray(pipe._pendingBuffers)) return;
  pipe._dispatch = function(buffer) {
    if (this._pendingBuffers.length) {
      // Let Playwright reassemble fragments, including split UTF-8 characters.
      dispatch.call(this, buffer);
      // A zero-length trailing slice would retain the whole chunk.
      if (this._pendingBuffers.length === 1 && this._pendingBuffers[0].length === 0)
        this._pendingBuffers.length = 0;
      return;
    }
    let start = 0;
    while (start < buffer.length) {
      const end = buffer.indexOf(0, start);
      if (end === -1) {
        this._pendingBuffers.push(buffer.subarray(start));
        return;
      }
      const message = buffer.toString('utf8', start, end);
      setImmediate(() => {
        if (this.onmessage) this.onmessage.call(null, JSON.parse(message));
      });
      start = end + 1;
    }
  };
}

(async () => {
  const { chromium } = require(config.package);
  // Full Chrome can report domain reliability in the background. The headless shell
  // has no such service and can play media through a synthetic audio output device.
  const args = [config.headed ? '--disable-domain-reliability' : '--disable-audio-output', ...(config.args || [])];
  const path = require('node:path');
  const chromiumPrototype = () => {
    const { server: core } = require(path.join(config.package, 'lib/coreBundle.js'));
    return Object.getPrototypeOf(core.createPlaywright({ sdkLanguage: 'javascript', isServer: true }).chromium);
  };
  if (config.headed) {
    // launchServer has no Chromium preference option. Seed the temporary profile in
    // pinned Playwright's preparation hook, before Chrome opens it. Playwright owns cleanup.
    const fs = require('node:fs/promises');
    const prototype = chromiumPrototype();
    const prepare = prototype.prepareUserDataDir;
    prototype.prepareUserDataDir = async function(options, userDataDir) {
      await prepare.call(this, options, userDataDir);
      const profile = path.join(userDataDir, 'Default');
      await fs.mkdir(profile, { recursive: true });
      await fs.writeFile(path.join(profile, 'Preferences'), JSON.stringify({ translate: { enabled: false } }));
    };
  } else if (require(path.join(config.package, 'package.json')).version === '1.65.1') {
    // Limit this internal hook to the one headless pipe in this launcher.
    const prototype = chromiumPrototype();
    const connect = prototype.connectToTransport;
    prototype.connectToTransport = function(transport, ...args) {
      prototype.connectToTransport = connect;
      decodeWholeMessages(transport);
      return connect.call(this, transport, ...args);
    };
  }
  // Headless runs Playwright's default headless build, the headless shell; headed full Chromium.
  const launched = await chromium.launchServer({
    headless: !config.headed,
    executablePath: process.env.BT_CHROMIUM_EXECUTABLE || undefined,
    host: config.host,
    port: config.port,
    args,
    handleSIGINT: false,
    handleSIGTERM: false,
    handleSIGHUP: false,
  });
  server = launched;
  server.on('close', (code, signal) => {
    if (closing) return;
    say({ closed: `the browser exited (${signal ? 'signal ' + signal : 'exit code ' + code})` });
    process.exit(2);
  });
  // Stopped while the browser started: it closes now.
  if (closing) {
    launched.close().catch(() => {}).then(() => closed(0));
    return;
  }
  say({ endpoint: server.wsEndpoint() });
})().catch((error) => {
  if (closing) return;
  closing = true;
  say({ error: plain(error) });
  process.exit(1);
});
