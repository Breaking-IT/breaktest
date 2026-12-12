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

(async () => {
  const path = require('node:path');
  const fs = require('node:fs');
  const coreBundlePath = path.resolve(path.join(config.package, 'lib/coreBundle.js'));
  // Minify Playwright's injected/utility JS payloads safely without modifying files on disk.
  {
    const REGEX_PRE_KW = new Set(['return', 'throw', 'case', 'delete', 'void', 'typeof', 'in', 'instanceof', 'new', 'else', 'do', 'yield', 'await', 'of', 'export', 'default']);
    const isIdStart = (ch) => { const c = ch.charCodeAt(0); return (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95 || c === 36 || c >= 128; };
    const isIdCont = (ch) => { const c = ch.charCodeAt(0); return isIdStart(ch) || (c >= 48 && c <= 57); };
    const minifyJsSafe = (src) => {
      const out = [], tplStack = [];
      let i = 0, n = src.length, lastSig = '', lastIdent = '';
      const push = (str, sig, ident = '') => { out.push(str); lastSig = sig; lastIdent = ident; };
      const canRegex = () => !lastSig ? true : lastSig === 'id' ? REGEX_PRE_KW.has(lastIdent) : !(lastSig === 'num' || lastSig === ')' || lastSig === ']' || lastSig === 'tplEnd' || lastSig === 'postInc');
      while (i < n) {
        const ch = src[i];
        if (ch === '/' && src[i + 1] === '/') { i += 2; while (i < n && src[i] !== '\n' && src[i] !== '\r') i++; continue; }
        if (ch === '/' && src[i + 1] === '*') { i += 2; while (i < n && !(src[i] === '*' && src[i + 1] === '/')) i++; i += 2; if (out.length && isIdCont(out[out.length - 1].slice(-1))) out.push(' '); continue; }
        if (ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r') {
          let hasNl = false;
          while (i < n && (src[i] === ' ' || src[i] === '\t' || src[i] === '\n' || src[i] === '\r')) { if (src[i] === '\n' || src[i] === '\r') hasNl = true; i++; }
          if (i >= n) break;
          const prevChunk = out.length ? out[out.length - 1] : '';
          const prevChar = prevChunk ? prevChunk[prevChunk.length - 1] : '';
          const nextChar = src[i];
          if (!prevChar || prevChar === '\n' || prevChar === ' ') continue;
          if (nextChar === '/' && (src[i + 1] === '/' || src[i + 1] === '*')) { if (hasNl) out.push('\n'); continue; }
          if (hasNl) {
            if (prevChar === '{' || prevChar === ';' || prevChar === ',' || prevChar === '(' || nextChar === '}' || nextChar === ')' || nextChar === ']') {
              if ((isIdCont(prevChar) && isIdCont(nextChar)) || (prevChar === nextChar && (prevChar === '+' || prevChar === '-' || prevChar === '/'))) out.push(' ');
            } else { out.push('\n'); lastSig = '\n'; lastIdent = ''; }
          } else if ((isIdCont(prevChar) && (isIdCont(nextChar) || nextChar === '\\')) || (prevChar === '+' && nextChar === '+') || (prevChar === '-' && nextChar === '-') || (prevChar === '/' && (nextChar === '/' || nextChar === '*'))) {
            out.push(' ');
          }
          continue;
        }
        if (ch === "'" || ch === '"') {
          let j = i + 1; while (j < n) { if (src[j] === '\\') { j += 2; continue; } if (src[j] === ch) { j++; break; } j++; }
          push(src.slice(i, j), 'str'); i = j; continue;
        }
        if (ch === '`') {
          let j = i + 1, done = false;
          while (j < n) {
            if (src[j] === '\\') { j += 2; continue; }
            if (src[j] === '$' && src[j + 1] === '{') { j += 2; push(src.slice(i, j), '{'); tplStack.push(0); i = j; done = true; break; }
            if (src[j] === '`') { j++; push(src.slice(i, j), 'tplEnd'); i = j; done = true; break; }
            j++;
          }
          if (!done) { push(src.slice(i), 'tplEnd'); i = n; }
          continue;
        }
        if (ch === '/' && canRegex()) {
          let j = i + 1, inCls = false;
          while (j < n) { if (src[j] === '\\') { j += 2; continue; } if (src[j] === '[') inCls = true; else if (src[j] === ']' && inCls) inCls = false; else if (src[j] === '/' && !inCls) { j++; break; } j++; }
          while (j < n && isIdStart(src[j])) j++;
          push(src.slice(i, j), 'regex'); i = j; continue;
        }
        if (isIdStart(ch)) { let j = i + 1; while (j < n && isIdCont(src[j])) j++; const id = src.slice(i, j); push(id, 'id', id); i = j; continue; }
        if ((ch >= '0' && ch <= '9') || (ch === '.' && src[i + 1] >= '0' && src[i + 1] <= '9')) {
          let j = i + 1; while (j < n && (isIdCont(src[j]) || src[j] === '.' || ((src[j] === '+' || src[j] === '-') && (src[j - 1] === 'e' || src[j - 1] === 'E')))) j++;
          push(src.slice(i, j), 'num'); i = j; continue;
        }
        if (ch === '{') { if (tplStack.length) tplStack[tplStack.length - 1]++; push('{', '{'); i++; continue; }
        if (ch === '}') {
          if (tplStack.length) {
            if (tplStack[tplStack.length - 1] === 0) {
              tplStack.pop();
              let j = i + 1, done = false;
              while (j < n) {
                if (src[j] === '\\') { j += 2; continue; }
                if (src[j] === '$' && src[j + 1] === '{') { j += 2; push(src.slice(i, j), '{'); tplStack.push(0); i = j; done = true; break; }
                if (src[j] === '`') { j++; push(src.slice(i, j), 'tplEnd'); i = j; done = true; break; }
                j++;
              }
              if (!done) { push(src.slice(i), 'tplEnd'); i = n; }
              continue;
            }
            tplStack[tplStack.length - 1]--;
          }
          push('}', '}'); i++; continue;
        }
        if ((ch === '+' && src[i + 1] === '+') || (ch === '-' && src[i + 1] === '-')) { push(ch + ch, 'postInc'); i += 2; continue; }
        push(ch, ch); i++;
      }
      return out.join('');
    };
    const minCache = Object.create(null);
    globalThis.__btMinifyCached = (key, src) => {
      if (minCache[key]) return minCache[key];
      try {
        const min = minifyJsSafe(src);
        new Function('const module = { exports: {} };\n' + min);
        return (minCache[key] = min);
      } catch {
        return (minCache[key] = src);
      }
    };
  }
  const patchBundle = (src, from, to, label) => {
    if (!src.includes(from)) throw new Error(`bt coreBundle patch failed (${label})`);
    return src.replace(from, to);
  };
  // Patch Playwright coreBundle in memory before it loads:
  // 1. Share Chromium's main target CDP session & allow periodic SPA Network resets.
  // 2. Evaluate immutable minified InjectedScript via Runtime.callFunctionOn (V8 compile cache).
  // 3. Batch PipeTransport2 writes/dispatches, defer CRSession ProtocolError creation,
  //    gate LongStandingScope stack capture behind DEBUG, and cache normalizeEvaluationExpression.
  const origReadFileSync = fs.readFileSync;
  fs.readFileSync = function(p) {
    let res = origReadFileSync.apply(this, arguments);
    if (typeof p === 'string' && path.resolve(p) === coreBundlePath && typeof res === 'string') {
      fs.readFileSync = origReadFileSync;
      {
          res = patchBundle(
            res,
            `      async send(progress2, method2, params2) {\n        return await progress2.race(this._send(method2, params2));\n      }\n      async detach(progress2) {\n        return await progress2.race(this._session.detach());\n      }`,
            `      async send(progress2, method2, params2) {
        if (method2 === "__bt.attach")
          return await progress2.race(this._btAttach(params2 || {}));
        if (this._btShared)
          return await progress2.race(this._btSharedSend(method2, params2));
        return await progress2.race(this._send(method2, params2));
      }
      async detach(progress2) {
        if (this._btShared) {
          this._btCleanup();
          eventsHelper.removeEventListeners(this._listeners);
          this._listeners = [];
          this.emit(_CDPSession.Events.Closed);
          return;
        }
        return await progress2.race(this._session.detach());
      }
      _btCleanup() {
        if (!this._btShared) return;
        eventsHelper.removeEventListeners(this._btShared.listeners);
        this._btShared.listeners = [];
        this._btShared = null;
      }
      async _btAttach(params2) {
        const page = this._btTargetPage;
        const mainClient = page?.delegate?._mainFrameSession?._client;
        if (!mainClient || mainClient._closed || mainClient._crashed)
          return {};
        if (!this._btShared) {
          eventsHelper.removeEventListeners(this._listeners);
          this._listeners = [eventsHelper.addEventListener(this._parentSession, "Target.detachedFromTarget", (event) => {
            if (event.sessionId === mainClient._sessionId) {
              this._btCleanup();
              this._onClose();
            }
          })];
          const listeners = [];
          for (const evName of params2.events || []) {
            listeners.push(eventsHelper.addEventListener(mainClient, evName, (evParams) => {
              this.emit(_CDPSession.Events.Event, { method: evName, params: evParams });
            }));
          }
          this._btShared = { mainClient, page, listeners, lastNetKey: "" };
          const sess = this._session;
          const detachTemp = () => { if (!sess._closed && sess._callbacks.size === 0) sess.detach().catch(() => {}); };
          if (sess._callbacks.size === 0) {
            detachTemp();
          } else {
            const origOnMsg = sess._onMessage.bind(sess);
            sess._onMessage = (obj) => {
              origOnMsg(obj);
              if (sess._callbacks.size === 0) {
                sess._onMessage = origOnMsg;
                detachTemp();
              }
            };
          }
        }
        await this._btApplyNetworkEnable(params2);
        return { mainFrameId: page.mainFrame()._id };
      }
      async _btApplyNetworkEnable(params2) {
        const maxTotal = Math.max(params2?.maxTotalBufferSize || 0, 2 << 20);
        const maxRes = Math.max(params2?.maxResourceBufferSize || 0, 1 << 20);
        const maxPost = params2?.maxPostDataSize ?? 65536;
        const key = maxTotal + ":" + maxRes + ":" + maxPost;
        this._btShared.netConfig = { maxTotalBufferSize: maxTotal, maxResourceBufferSize: maxRes, maxPostDataSize: maxPost };
        if (this._btShared.lastNetKey === key) return;
        this._btShared.lastNetKey = key;
        await this._btShared.mainClient.send("Network.enable", this._btShared.netConfig);
      }
      async _btResetNetwork() {
        const s = this._btShared;
        const nm = s?.page?.delegate?._networkManager;
        if (!s || !nm || s.mainClient._closed || s.mainClient._crashed)
          return { reset: false };
        let active = 0;
        for (const req of nm._requestIdToRequest.values()) {
          const resp = req.request?._existingResponse?.();
          const ct = resp?.headers?.()?.find?.((h) => h.name.toLowerCase() === "content-type")?.value || "";
          if (!ct.includes("text/event-stream"))
            active++;
        }
        if (active > 0)
          return { reset: false, active };
        const p1 = s.mainClient.send("Network.disable");
        const p2 = s.mainClient.send("Network.enable", s.netConfig || { maxTotalBufferSize: 2 << 20, maxResourceBufferSize: 1 << 20, maxPostDataSize: 65536 });
        const info = { session: s.mainClient, workerFrame: null };
        const p3 = nm._extraHTTPHeaders.length ? nm._setExtraHTTPHeadersForSession(info) : Promise.resolve();
        const p4 = nm._offline ? nm._setOfflineForSession(info) : Promise.resolve();
        const p5 = nm._protocolRequestInterceptionEnabled ? nm._updateProtocolRequestInterceptionForSession(info) : Promise.resolve();
        await Promise.all([p1, p2, p3, p4, p5]);
        return { reset: true };
      }
      async _btSharedSend(method2, params2) {
        const s = this._btShared;
        if (method2 === "__bt.resetNetwork")
          return await this._btResetNetwork();
        if (method2 === "Page.getFrameTree")
          return { frameTree: { frame: { id: s.page.mainFrame()._id } } };
        if (method2 === "Page.enable" || method2 === "Page.setLifecycleEventsEnabled")
          return {};
        if (method2 === "Network.enable") {
          await this._btApplyNetworkEnable(params2);
          return {};
        }
        return await s.mainClient.send(method2, params2);
      }`,
            'sharedCdp.send'
          );
          res = patchBundle(
            res,
            `        const rootSession = await this._browser._clientRootSession();\n        return rootSession.attachToTarget(targetId);`,
            `        const rootSession = await this._browser._clientRootSession();
        const cdpSession = await rootSession.attachToTarget(targetId);
        if (page instanceof Page)
          cdpSession._btTargetPage = page;
        return cdpSession;`,
            'sharedCdp.attach'
          );
        }
        {
          res = patchBundle(
            res,
            `      async rawEvaluateHandle(context, expression2) {
        const { exceptionDetails, result: remoteObject } = await this._client.send("Runtime.evaluate", {
          expression: expression2,
          contextId: this._contextId
        }).catch(rewriteError);
        if (exceptionDetails)
          throw new JavaScriptErrorInEvaluate(getExceptionMessage(exceptionDetails));
        return createHandle(context, remoteObject);
      }`,
            `      async rawEvaluateHandle(context, expression2) {
        const { exceptionDetails, result: remoteObject } = await this._client.send("Runtime.evaluate", {
          expression: expression2,
          contextId: this._contextId
        }).catch(rewriteError);
        if (exceptionDetails)
          throw new JavaScriptErrorInEvaluate(getExceptionMessage(exceptionDetails));
        return createHandle(context, remoteObject);
      }
      async rawCallFunctionOnHandle(context, functionDeclaration, args) {
        const { exceptionDetails, result: remoteObject } = await this._client.send("Runtime.callFunctionOn", {
          functionDeclaration,
          executionContextId: this._contextId,
          arguments: args.map((value2) => ({ value: value2 }))
        }).catch(rewriteError);
        if (exceptionDetails)
          throw new JavaScriptErrorInEvaluate(getExceptionMessage(exceptionDetails));
        return createHandle(context, remoteObject);
      }`,
            'CRExecutionContext.rawCallFunctionOnHandle'
          );
          res = patchBundle(
            res,
            `      _utilityScript() {
        if (!this._utilityScriptPromise) {
          const globalsSnapshot = this._noUtilityWorld ? mainWorldGlobalsSnapshotSource : "";
          const source14 = \`
      (() => {
        \${globalsSnapshot}
        const module = {};
        \${source4}
        return new (module.exports.UtilityScript())(globalThis, \${isUnderTest()});
      })();\`;
          this._utilityScriptPromise = this.raceAgainstContextDestroyed(this.delegate.rawEvaluateHandle(this, source14)).then((handle) => {
            handle._setPreview("UtilityScript");
            return handle;
          });
        }
        return this._utilityScriptPromise;
      }`,
            `      _utilityScript() {
        if (!this._utilityScriptPromise) {
          const noUtil = !!this._noUtilityWorld;
          const underTest = isUnderTest();
          const key = (noUtil ? "1:" : "0:") + underTest;
          let source14 = globalThis.__btUtilSrcCache?.[key];
          if (!source14) {
            const globalsSnapshot = noUtil ? mainWorldGlobalsSnapshotSource : "";
            const min4 = globalThis.__btMinifyCached("u4", source4);
            source14 = \`\\n      (() => {\\n        \${globalsSnapshot}\\n        const module = {};\\n        \${min4}\\n        return new (module.exports.UtilityScript())(globalThis, \${underTest});\\n      })();\`;
            (globalThis.__btUtilSrcCache || (globalThis.__btUtilSrcCache = Object.create(null)))[key] = source14;
          }
          this._utilityScriptPromise = this.raceAgainstContextDestroyed(this.delegate.rawEvaluateHandle(this, source14)).then((handle) => {
            handle._setPreview("UtilityScript");
            return handle;
          });
        }
        return this._utilityScriptPromise;
      }`,
            'ExecutionContext._utilityScript'
          );
          res = patchBundle(
            res,
            `          const globalsSnapshot = this.frame._page.delegate.noUtilityWorld?.() ? mainWorldGlobalsSnapshotSource : "";
          const source14 = \`
        (() => {
        \${globalsSnapshot}
        const module = {};
        \${source5}
        return new (module.exports.InjectedScript())(globalThis, \${JSON.stringify(options)});
        })();
      \`;
          this._injectedScriptPromise = this.rawEvaluateHandle(source14).then((handle) => {
            handle._setPreview("InjectedScript");
            return handle;
          });`,
            `          const noUtil = !!this.frame._page.delegate.noUtilityWorld?.();
          const min5 = globalThis.__btMinifyCached("i5", source5);
          let handlePromise;
          if (typeof this.delegate.rawCallFunctionOnHandle === "function") {
            const key = noUtil ? "1" : "0";
            let fnDecl = globalThis.__btInjFnCache?.[key];
            if (!fnDecl) {
              const globalsSnapshot = noUtil ? mainWorldGlobalsSnapshotSource : "";
              fnDecl = \`function(options){\${globalsSnapshot}\\nconst module={};\\n\${min5}\\nreturn new (module.exports.InjectedScript())(globalThis,options);}\`;
              (globalThis.__btInjFnCache || (globalThis.__btInjFnCache = Object.create(null)))[key] = fnDecl;
            }
            handlePromise = this.raceAgainstContextDestroyed(this.delegate.rawCallFunctionOnHandle(this, fnDecl, [options]));
          } else {
            const globalsSnapshot = noUtil ? mainWorldGlobalsSnapshotSource : "";
            const source14 = \`\\n        (() => {\\n        \${globalsSnapshot}\\n        const module = {};\\n        \${min5}\\n        return new (module.exports.InjectedScript())(globalThis, \${JSON.stringify(options)});\\n        })();\\n      \`;
            handlePromise = this.rawEvaluateHandle(source14);
          }
          this._injectedScriptPromise = handlePromise.then((handle) => {
            handle._setPreview("InjectedScript");
            return handle;
          });`,
            'FrameExecutionContext.injectedScript'
          );
        }
        {
          res = patchBundle(
            res,
            `      send(message) {
        if (this._closed)
          throw new Error("Pipe has been closed");
        this._pipeWrite.write(JSON.stringify(message));
        this._pipeWrite.write("\\0");
      }
      close() {
        throw new Error("unimplemented");
      }
      _dispatch(buffer) {
        let end = buffer.indexOf("\\0");
        if (end === -1) {
          this._pendingBuffers.push(buffer);
          return;
        }
        this._pendingBuffers.push(buffer.slice(0, end));
        const message = Buffer.concat(this._pendingBuffers).toString();
        setImmediate(() => {
          if (this.onmessage)
            this.onmessage.call(null, JSON.parse(message));
        });
        let start3 = end + 1;
        end = buffer.indexOf("\\0", start3);
        while (end !== -1) {
          const message2 = buffer.toString(void 0, start3, end);
          setImmediate(() => {
            if (this.onmessage)
              this.onmessage.call(null, JSON.parse(message2));
          });
          start3 = end + 1;
          end = buffer.indexOf("\\0", start3);
        }
        this._pendingBuffers = [buffer.slice(start3)];
      }`,
            `      send(message) {
        if (this._closed)
          throw new Error("Pipe has been closed");
        this._pipeWrite.write(JSON.stringify(message) + "\\0");
      }
      close() {
        throw new Error("unimplemented");
      }
      _dispatch(buffer) {
        let end = buffer.indexOf("\\0");
        if (end === -1) {
          this._pendingBuffers.push(buffer);
          return;
        }
        const messages = [];
        if (this._pendingBuffers.length === 0) {
          messages.push(buffer.toString("utf8", 0, end));
        } else {
          this._pendingBuffers.push(buffer.subarray(0, end));
          messages.push(Buffer.concat(this._pendingBuffers).toString());
        }
        let start3 = end + 1;
        end = buffer.indexOf("\\0", start3);
        while (end !== -1) {
          messages.push(buffer.toString("utf8", start3, end));
          start3 = end + 1;
          end = buffer.indexOf("\\0", start3);
        }
        this._pendingBuffers = start3 < buffer.length ? [buffer.subarray(start3)] : [];
        setImmediate(() => {
          for (let i = 0; i < messages.length; i++) {
            if (this.onmessage)
              this.onmessage.call(null, JSON.parse(messages[i]));
          }
        });
      }`,
            'nodeFast.PipeTransport2'
          );
          res = patchBundle(
            res,
            `      async send(method2, params2) {
        if (this._crashed || this._closed || this._connection._closed || this._connection._browserDisconnectedLogs)
          throw new ProtocolError(this._crashed ? "crashed" : "closed", void 0, this._connection._browserDisconnectedLogs);
        const id = this._connection._rawSend(this._sessionId, method2, params2);
        return new Promise((resolve, reject) => {
          this._callbacks.set(id, { resolve, reject, error: new ProtocolError("error", method2) });
        });
      }
      _sendMayFail(method2, params2) {
        return this.send(method2, params2).catch((error) => debugLogger.log("error", error));
      }
      _onMessage(object) {
        if (object.id && this._callbacks.has(object.id)) {
          const callback = this._callbacks.get(object.id);
          this._callbacks.delete(object.id);
          if (object.error) {
            callback.error.setMessage(object.error.message);
            callback.reject(callback.error);
          } else {
            callback.resolve(object.result);
          }`,
            `      async send(method2, params2) {
        if (this._crashed || this._closed || this._connection._closed || this._connection._browserDisconnectedLogs)
          throw new ProtocolError(this._crashed ? "crashed" : "closed", void 0, this._connection._browserDisconnectedLogs);
        const id = this._connection._rawSend(this._sessionId, method2, params2);
        return new Promise((resolve, reject) => {
          this._callbacks.set(id, { resolve, reject, method: method2 });
        });
      }
      _sendMayFail(method2, params2) {
        return this.send(method2, params2).catch((error) => debugLogger.log("error", error));
      }
      _onMessage(object) {
        if (object.id && this._callbacks.has(object.id)) {
          const callback = this._callbacks.get(object.id);
          this._callbacks.delete(object.id);
          if (object.error) {
            const err = new ProtocolError("error", callback.method);
            err.setMessage(object.error.message);
            callback.reject(err);
          } else {
            callback.resolve(object.result);
          }`,
            'nodeFast.CRSession.send'
          );
          res = patchBundle(
            res,
            `      _rejectPendingCallbacks(message) {
        for (const callback of this._callbacks.values()) {
          callback.error.setMessage(message);
          callback.error.type = this._crashed ? "crashed" : "closed";
          callback.error.logs = this._connection._browserDisconnectedLogs;
          callback.reject(callback.error);
        }
        this._callbacks.clear();
      }`,
            `      _rejectPendingCallbacks(message) {
        const type3 = this._crashed ? "crashed" : "closed";
        const logs = this._connection._browserDisconnectedLogs;
        for (const callback of this._callbacks.values()) {
          const err = new ProtocolError(type3, callback.method, logs);
          err.setMessage(message);
          callback.reject(err);
        }
        this._callbacks.clear();
      }`,
            'nodeFast.CRSession.reject'
          );
          res = patchBundle(
            res,
            `      async _race(promises2, safe, defaultValue) {
        const terminatePromise = new ManualPromise();
        const frames = (new Error().stack || "").split("\\n");`,
            `      async _race(promises2, safe, defaultValue) {
        const terminatePromise = new ManualPromise();
        const frames = process.env.DEBUG ? (new Error().stack || "").split("\\n") : [];`,
            'nodeFast.LongStandingScope._race'
          );
          res = patchBundle(
            res,
            `function normalizeEvaluationExpression(expression2, isFunction2) {
  expression2 = expression2.trim();
  if (isFunction2) {
    try {
      new Function("(" + expression2 + ")");
    } catch (e1) {
      if (expression2.startsWith("async "))
        expression2 = "async function " + expression2.substring("async ".length);
      else
        expression2 = "function " + expression2;
      try {
        new Function("(" + expression2 + ")");
      } catch (e2) {
        throw new Error("Passed function is not well-serializable!");
      }
    }
  }
  if (/^(async)?\\s*function(\\s|\\()/.test(expression2))
    expression2 = "(" + expression2 + ")";
  return expression2;
}`,
            `const _btNormExprCache = /* @__PURE__ */ new Map();
function normalizeEvaluationExpression(expression2, isFunction2) {
  const cacheable = expression2.length <= 16384;
  const cacheKey = cacheable ? (isFunction2 ? "1:" : "0:") + expression2 : "";
  if (cacheable) {
    const cached = _btNormExprCache.get(cacheKey);
    if (cached !== void 0) return cached;
  }
  expression2 = expression2.trim();
  if (isFunction2) {
    try {
      new Function("(" + expression2 + ")");
    } catch (e1) {
      if (expression2.startsWith("async "))
        expression2 = "async function " + expression2.substring("async ".length);
      else
        expression2 = "function " + expression2;
      try {
        new Function("(" + expression2 + ")");
      } catch (e2) {
        throw new Error("Passed function is not well-serializable!");
      }
    }
  }
  if (/^(async)?\\s*function(\\s|\\()/.test(expression2))
    expression2 = "(" + expression2 + ")";
  if (cacheable) {
    if (_btNormExprCache.size >= 512) _btNormExprCache.clear();
    _btNormExprCache.set(cacheKey, expression2);
  }
  return expression2;
}`,
            'nodeFast.normalizeEvaluationExpression'
          );
        }
    }
    return res;
  };
  const { chromium } = require(config.package);
  // Full Chrome can report domain reliability in the background. The headless shell
  // has no such service and can play media through a synthetic audio output device.
  const args = [config.headed ? '--disable-domain-reliability' : '--disable-audio-output', ...(config.args || [])];
  if (config.headed) {
    // launchServer has no Chromium preference option. Seed the temporary profile in
    // pinned Playwright's preparation hook, before Chrome opens it. Playwright owns cleanup.
    const path = require('node:path');
    const fs = require('node:fs/promises');
    const { server: core } = require(path.join(config.package, 'lib/coreBundle.js'));
    const browserType = core.createPlaywright({ sdkLanguage: 'javascript', isServer: true }).chromium;
    const prototype = Object.getPrototypeOf(browserType);
    const prepare = prototype.prepareUserDataDir;
    prototype.prepareUserDataDir = async function(options, userDataDir) {
      await prepare.call(this, options, userDataDir);
      const profile = path.join(userDataDir, 'Default');
      await fs.mkdir(profile, { recursive: true });
      await fs.writeFile(path.join(profile, 'Preferences'), JSON.stringify({ translate: { enabled: false } }));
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
