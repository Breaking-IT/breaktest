<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { tick, onMount, untrack } from "svelte";
  import type { Endpoint, GeneratorSession } from "./generators.svelte";
  import { endpointProblem, generatorAddress, generatorAddresses } from "./generator-selection";

  let { session: s, id, endpoint, adding, cancel, done }: {
    session: GeneratorSession;
    id?: string;
    endpoint?: Endpoint;
    adding: boolean;
    cancel: () => void;
    done: () => void;
  } = $props();

  // Only Save publishes a draft, including edits to unselected generators.
  const info = $derived(id ? s.peers[id] ?? s.known[id] : undefined);
  const selected = $derived(!!id && Object.hasOwn(s.options.targets, id));
  const initial = untrack(() => id && (s.options.targets[id] ?? s.options.inactive[id]));

  let location = $state(untrack(() => initial ? initial.location : info?.location ?? ""));
  let draft = $state(untrack(() => endpoint && { ...endpoint }));
  let auth = $state(untrack(() => draft?.shared ? "shared" : draft?.token || adding ? "custom" : "none"));
  const missingToken = $derived(!!draft && (auth === "custom" ? !draft.token.trim() : auth === "shared" && !s.settings.shared.trim()));
  let saving = $state(false);
  let address = $state<HTMLInputElement | HTMLTextAreaElement>();
  let locationField = $state<HTMLInputElement>();
  const original = untrack(() => generatorAddress(endpoint?.url ?? "", false, !adding));
  let host = $state(original.host);
  let tls = $state(original.tls);
  const url = $derived(generatorAddress(host, tls).url);
  const batch = $derived(adding ? generatorAddresses(host, tls, draft?.proxy, s.listenAddress) : null);
  const problem = $derived(batch?.problem ?? (draft ? endpointProblem(url, draft.proxy, s.listenAddress) : ""));
  function changeHost(input: HTMLInputElement | HTMLTextAreaElement) {
    if (adding && /[\r\n,;]/.test(input.value)) {
      host = input.value;
      return;
    }
    const next = generatorAddress(input.value, tls);
    tls = next.tls;
    host = next.host;
    if (input.value !== host) input.value = host;
  }

  onMount(() => {
    void tick().then(() => (adding ? address : locationField ?? address)?.focus());
  });

  async function save() {
    if (saving || missingToken || problem) return;
    saving = true;
    try {
      if (draft) {
        const base = { ...draft, shared: auth === "shared", token: auth === "custom" ? draft.token.trim() : "", proxy: draft.proxy.trim() };
        if (batch) {
          if (!(await s.addEndpoints(batch.urls.map(url => ({
            ...base, url, label: crypto.randomUUID(), insecure: url.startsWith("wss:") && base.insecure
          }))))) return;
        } else {
          const entry = { ...base, url: url === original.url ? draft.url : url, insecure: tls && draft.insecure };
          const changed = (Object.keys(entry) as (keyof Endpoint)[]).some(key => entry[key] !== endpoint?.[key]);
          if ((changed || s.connectionErrors[draft.label]) && !(await s.saveEndpoint(entry))) return;
        }
      }
      if (id) {
        const targets = selected ? s.options.targets : s.options.inactive;
        targets[id] = { weight: initial ? initial.weight : 1, location: location.trim() };
        s.save();
      }
      done();
    } finally {
      saving = false;
    }
  }
</script>

<div class="editor">
  {#if !adding}<h2>{id ?? "Edit connection"}</h2>{/if}
  {#if info}
    <p>{info.ip && info.ip !== id ? info.ip+" · " : ""}{info.os} · bt {info.version} · {info.cpu} CPUs{info.memory ? " · "+(info.memory/1073741824).toFixed(1)+" GiB" : ""}</p>
  {/if}
  {#if id}
    <h3>Flow settings</h3>
    <label>Location <input bind:this={locationField} bind:value={location} placeholder={info?.location || "Optional"}/></label>
    {#if info?.connection === "incoming"}
      <p>This generator connects to Studio. Manage the listener under Connections.</p>
    {/if}
  {/if}

  {#if draft}
    {#if !adding}<h3>Connection</h3>{/if}
    {#if adding}
      <label>IPs or hostnames
        <textarea bind:this={address} rows="3" placeholder={"192.0.2.10\n192.0.2.11:7359\n192.0.2.16/30"} value={host} oninput={e=>changeHost(e.currentTarget)} spellcheck="false"></textarea>
      </label>
      <small>Separate with new lines, commas or semicolons. IPv4 ranges /29 to /32 include every address. Default port 7357.</small>
    {:else}
      <label>IP or hostname <input bind:this={address} placeholder="host or host:7357" value={host} oninput={e=>changeHost(e.currentTarget)} spellcheck="false"/></label>
    {/if}
    <label>Use TLS <input type="checkbox" bind:checked={tls}/></label>
    <label>Authentication
      <Dropdown bind:value={auth} aria-label="Authentication" options={[
        {value:"shared", label:"Shared token" + (s.settings.shared.trim() ? "" : " (not set)"), disabled:!s.settings.shared.trim()},
        {value:"custom", label:"Generator token"},
        {value:"none", label:"No authentication"},
      ]}/>
    </label>
    {#if auth === "custom"}
      <label>Generator token <input type="password" placeholder="Paste the token from the generator" autocomplete="off" bind:value={draft.token}/></label>
    {:else if auth === "shared"}
      <small>Uses the shared token saved in Connections.</small>
    {:else}
      <small>For generators started with --no-auth.</small>
    {/if}
    <label>HTTP proxy <input placeholder="Optional · http://host:port" type="password" autocomplete="off" bind:value={draft.proxy}/></label>
    {#if tls || batch?.urls.some(u=>u.startsWith("wss://"))}<label>Ignore certificate errors <input type="checkbox" bind:checked={draft.insecure}/></label>{/if}
    {#if problem && host}<small role="alert">{problem}</small>{/if}
    {#if s.connectionErrors[draft.label]}<p role="alert">{s.connectionErrors[draft.label]}</p>{/if}
  {/if}
  {#if s.error}<p role="alert">{s.error}</p>{/if}
  <div class="actions">
    {#if batch?.urls.length}<small>{batch.urls.length} {batch.urls.length===1?"address":"addresses"}</small>{/if}
    <button type="button" disabled={saving} onclick={cancel}>Cancel</button>
    <button type="button" class="primary" disabled={saving || missingToken || !!problem} onclick={save}>
      {adding ? "Save and connect" : "Save"}
    </button>
  </div>
</div>

<style>
  h2 { margin:0; overflow-wrap:anywhere }
  h3 { margin:20px 0 10px; font-size:1em }
  .editor label { display:grid; grid-template-columns:min(12em, 40%) minmax(0,1fr); align-items:center; gap:10px; margin:9px 0 }
  textarea { min-width:0; resize:vertical; padding:6px; font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:6px }
  .actions small { margin-right:auto; align-self:center }
  input { min-width:0; margin:0 }
  input[type=checkbox] { justify-self:start }
  p, small { color:var(--dim); overflow-wrap:anywhere }

  [role=alert] { color:var(--bad) }
  .actions { display:flex; gap:8px; justify-content:flex-end; padding-top:16px; border-top:1px solid var(--line); margin-top:20px }
</style>
