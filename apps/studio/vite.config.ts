import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// Tauri expects a fixed port and ignores its own Rust sources.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // The editor's language service reads the declarations of the host module from packages/breaktest
  // (outside this folder, `?raw`), so the dev server may serve that folder too.
  server: { port: 1420, strictPort: true, watch: { ignored: ["**/src-tauri/**"] }, fs: { allow: [".", "../../packages/breaktest", "../../crates/bt-report/assets/compatibility.mjs", "../../LICENSE"] } },
  // The TypeScript language service runs in a module worker (src/lib/ts-worker.ts).
  worker: { format: "es" },
});
