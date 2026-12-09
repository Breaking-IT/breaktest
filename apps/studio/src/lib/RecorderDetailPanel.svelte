<script lang="ts">
  import { untrack } from "svelte";
  import type { Backend, RecorderDetail, RecorderHeader, RecorderBody } from "./backend";

  let { api, id, row, onclose }: {
    api: Backend;
    id: number;
    row: { url: string; method: string; status?: number | null };
    onclose: () => void;
  } = $props();
  let detail = $state.raw<RecorderDetail | null>(null);
  let error = $state("");
  $effect(() => {
    const pending = row.status === undefined;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function refresh() {
      try {
        const next = await api.recordRequestDetail(id, detail?.revision);
        if (!active) return;
        if (next) detail = next;
        error = "";
      } catch (e) {
        if (active) error = String(e);
        return;
      }
      if (active && pending) timer = setTimeout(refresh, 750);
    }
    untrack(() => void refresh());
    return () => { active = false; clearTimeout(timer); };
  });

  function headers(values: RecorderHeader[] | null) {
    return values?.map(h => h.name + ": " + h.value).join("\n") ?? "";
  }
</script>

{#snippet body(title: string, value: RecorderBody | null, streaming = false)}
  <h4>{title}{value?.base64 ? " (base64)" : ""}</h4>
  <pre>{value ? value.text || "Empty body" : streaming ? "Streaming event data" : row.status === undefined ? "Pending…" : "Unavailable"}</pre>
{/snippet}

<section aria-label="Request details">
  <header><strong>{row.method}</strong><button onclick={onclose} aria-label="Close request details">×</button></header>
  <pre class="url">{row.url}</pre>
  {#if error}<p>{error}</p>
  {:else if detail}
    <h4>Request headers</h4>
    <pre>{headers(detail.requestHeaders) || "No headers"}</pre>
    {@render body("Request body", detail.requestBody)}
    <h4>Response headers</h4>
    <pre>{detail.responseHeaders ? headers(detail.responseHeaders) || "No headers" : row.status === undefined ? "Pending…" : "Unavailable"}</pre>
    {@render body("Response body", detail.responseBody, detail.streamed)}
  {:else}<p>Loading request details…</p>{/if}
</section>

<style>
  section { height: 56vh; overflow: auto; min-width: 0; box-sizing: border-box; padding: 10px 12px; border: 1px solid var(--line); border-radius: 6px; }
  header { display: flex; align-items: center; justify-content: space-between; }
  h4 { margin: 14px 0 4px; }
  pre { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px; user-select: text; }
  .url { margin-top: 6px; }
</style>
