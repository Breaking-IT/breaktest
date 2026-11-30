'use strict';
// Starts Playwright browser servers for `bt run --browser-endpoint` and prints their WebSocket
// endpoints as one JSON line: {"endpoints": [...], "cdpPorts": [...]}. A local check tool, not
// part of bt; the Playwright it loads must be the version bt pins (1.58.2).
//
//   node launch-server.js [--playwright <playwright-core dir>] [--count N]
//                         [--channel shell|chromium] [--headed] [--cdp-port-base P]
//
// The servers stop when stdin closes, on SIGINT or SIGTERM.
const argv = process.argv.slice(2);
const arg = (name, fallback) => {
  const i = argv.indexOf('--' + name);
  return i >= 0 ? argv[i + 1] : fallback;
};
const { chromium } = require(arg('playwright', 'playwright-core'));
const count = Number(arg('count', 1));
const channel = arg('channel', 'shell');
const cdpBase = arg('cdp-port-base', null);
const headed = argv.includes('--headed');

const servers = [];
let closing = false;
async function shutdown(code) {
  if (closing) return;
  closing = true;
  await Promise.allSettled(servers.map((s) => s.close()));
  process.exit(code);
}

(async () => {
  const endpoints = [];
  const cdpPorts = [];
  for (let i = 0; i < count; i++) {
    const options = { headless: !headed, handleSIGINT: false, handleSIGTERM: false, handleSIGHUP: false };
    if (channel === 'chromium' || headed) options.channel = 'chromium';
    if (cdpBase !== null) {
      const port = Number(cdpBase) + i;
      options.args = [`--remote-debugging-port=${port}`];
      cdpPorts.push(port);
    }
    const server = await chromium.launchServer(options);
    servers.push(server);
    endpoints.push(server.wsEndpoint());
  }
  process.stdout.write(JSON.stringify({ endpoints, cdpPorts }) + '\n');
})().catch((e) => {
  process.stderr.write('launch-server.js failed: ' + (e && e.stack || e) + '\n');
  shutdown(1);
});

process.on('SIGTERM', () => shutdown(0));
process.on('SIGINT', () => shutdown(0));
process.stdin.resume();
process.stdin.on('end', () => shutdown(0));
process.stdin.on('error', () => shutdown(0));
