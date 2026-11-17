import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// The browser Studio against a running `bt studio`: BT_STUDIO_API=http://127.0.0.1:<port>.
// That server only answers its own origin, so the proxy sends its address as Host and Origin.
const api = process.env.BT_STUDIO_API;
const proxy = api ? { "/api": { target: api, changeOrigin: true, configure: (server: { on(event: "proxyReq", handler: (request: { setHeader(name: string, value: string): void }) => void): void }) => server.on("proxyReq", (request) => request.setHeader("origin", api)) } } : undefined;

// Tauri expects a fixed port and ignores its own Rust sources.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // The editor's language service reads the declarations of the host module from packages/breaktest
  // (outside this folder, `?raw`), so the dev server may serve that folder too.
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] }, proxy, fs: { allow: [".", "../../packages/breaktest"] } },
  // The TypeScript language service runs in a module worker (src/lib/ts-worker.ts).
  worker: { format: "es" },
});
