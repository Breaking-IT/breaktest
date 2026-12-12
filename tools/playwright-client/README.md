# Playwright client for browser flows

bt's browser flows run Playwright's own client inside the flow's V8 isolate. It talks to a
Playwright browser server (`chromium.launchServer`) over one WebSocket per virtual user. This
folder builds that client into `crates/bt-engine/src/browser/playwright-client.js`, which is
committed and embedded in `bt`; building bt needs no Node.

- `entry.ts`: what the bundle exposes to bt's glue (`crates/bt-engine/src/script/browser.js`).
- `shims/`: a `Uint8Array`-based `Buffer`, stubs for the Node modules the client imports, and
  isolate versions of the Node-backed `@utils` modules it uses (`utils.js`: ids, no debug log, no
  async zones) and of `colors/safe` (`colors.js`: plain text). Since 1.59 the client has no
  platform layer of its own: `build.sh` swaps these in by alias.
- `build.sh`: bundles a Playwright checkout at the pinned release (see the variables at its top)
  with the pinned esbuild, and wraps it in a factory so its timers stay private.
- `network.patch`: applied only to a temporary copy of the pinned client. Build the
  provisional header indexes when a flow reads them and allocate a response completion
  promise only when a flow waits for it. Keep the protocol and the lifetime of request
  and response handles unchanged. Review this patch when updating Playwright.
- `channels.patch` defers the child registry, event tables and async listener tracking
  until the channel needs them. Most requests and responses never use them. When
  upgrading Playwright, also check session reset in `script/browser.js` for targets
  with no listeners at creation.
- `launch-server.js`, `site.js`: a browser server and a small test site for local checks.
- `profile-chromium.js` collects detailed Chromium memory dumps of one shop renderer.
  Start `node tools/playwright-client/site.js 8080` first. Use an absolute path to the
  pinned Playwright package and set `PLAYWRIGHT_BROWSERS_PATH` if needed. The second
  argument is the number of shop iterations between collections. Each visits three
  documents. For example, to compare the previous and current settings, run

    ```sh
    node tools/playwright-client/profile-chromium.js "$PW" 3 --js-flags=--max-semi-space-size=4,--single-threaded-gc
    node tools/playwright-client/profile-chromium.js "$PW" 1 --js-flags=--max-semi-space-size=4,--single-threaded-gc,--no-memory-pool
    ```

  The probe omits think time and pauses for dumps. Use it to compare allocator
  counters before and after collection. These counters can overlap, and live malloc
  allocations are part of the malloc total. Use the separate load benchmark for
  physical footprint and CPU at scale.
- `benchmark-retention.js`: replay 5,000 navigation request/response pairs through the
  embedded client, keeping every handle live. Compare the JS heap of two bundles in
  separate Node processes. For end-to-end memory and CPU, use the [shop benchmark](../../docs/BROWSER-SERVERS.md#reproducing-the-comparison).

    ```sh
    node --expose-gc tools/playwright-client/benchmark-retention.js /path/to/previous-bundle.js
    node --expose-gc tools/playwright-client/benchmark-retention.js
    ```

To rebuild after changing the version (also in `crates/bt-engine/src/browser/version.rs`):

    git clone --depth 1 --branch v1.65.1 https://github.com/microsoft/playwright.git <dir>
    ESBUILD=<esbuild 0.28.1> tools/playwright-client/build.sh <dir>

`build-types.js` writes `packages/breaktest/playwright.d.ts`, the types of what `vu.page()`,
`vu.browserContext()` and `vu.browser()` return, from an installed `playwright-core` of the
same version (also committed; `--docs=full|summary|none` picks how much documentation is kept,
`summary` is the committed one):

    node tools/playwright-client/build-types.js <node_modules/playwright-core>

Playwright is Copyright (c) Microsoft Corporation and licensed under the Apache License 2.0:
see `LICENSE` and `NOTICE` here.
