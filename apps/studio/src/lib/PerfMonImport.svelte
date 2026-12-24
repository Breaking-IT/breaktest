<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  let { path, runId, onImported }: {path:string; runId:string; onImported:(stream:string)=>void} = $props();
  let importing = $state(false);
  let importStatus = $state("");
  let importError = $state("");
  $effect(() => {
    if (!importStatus) return;
    const timer = setTimeout(() => (importStatus = ""), 12000);
    return () => clearTimeout(timer);
  });

  type Imported = {
    recovered?: number;
    firstStream: string | null;
    values: number;
    series: number;
    matched: number;
    outside: number;
    missing: number;
  };
  $effect(() => {
    void runId;
    importStatus = importError = "";
  });
  async function importLogs() {
    const id = runId,
      project = path;
    importing = true;
    importStatus = importError = "";
    try {
      const result = await invoke<Imported | null>("monitoring_import_perfmon", {
        path: project,
        id,
        offset: null,
      });
      if (!result || runId !== id || path !== project) return;
      importStatus =
        (result.values
          ? `Added ${result.values} readings across ${result.series} series.`
          : "These readings are already present.") +
        ` ${result.matched} rows inside the test window, ${result.outside} outside, ${result.missing} missing values.` +
        (result.recovered ? " Recovered BLG alignment in memory. Verify readings against the source." : "");
      if (result.values || result.matched) {
        onImported(result.firstStream ?? "");
      }
    } catch (e) {
      if (runId === id && path === project) importError = String(e);
    } finally {
      importing = false;
    }
  }
</script>

<button onclick={importLogs} disabled={importing}>{importing ? "Importing…" : "Import PerfMon…"}</button>
{#if importStatus}<span role="status">{importStatus}</span>{/if}
{#if importError}<span role="alert">{importError}</span>{/if}

<style>
  span { font-size:12px; flex:1 1 200px; overflow-wrap:anywhere }
  [role="alert"] { color:var(--bad) }
</style>
