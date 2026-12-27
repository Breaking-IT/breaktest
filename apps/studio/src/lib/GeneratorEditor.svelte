<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { tick, onMount, untrack } from "svelte";
  import type { Endpoint, GeneratorSession } from "./generators.svelte";
  import { availableSources, aliasRange, endpointProblem, generatorAddress, generatorAddresses } from "./generator-selection";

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
  let sourceIps = $state<string[]>(untrack(() => initial ? [...(initial.sourceIps ?? [])] : []));
  const interfaces = $derived(Object.entries(info?.interfaces ?? {}));
  $effect(() => {
    const kept = availableSources(sourceIps, id ? s.peers[id]?.interfaces : undefined);
    if (kept.length !== sourceIps.length) sourceIps = kept;
  });
  const selectedIps = $derived(new Set(sourceIps));
  function selectIps(ips: string[], checked: boolean) {
    sourceIps = checked ? [...new Set([...sourceIps, ...ips])] : sourceIps.filter(ip => !ips.includes(ip));
  }

  let device = $state("");
  let startIp = $state("");
  let count = $state<number | undefined>(10);
  const devices = $derived(interfaces.filter(([, ips]) => ips.some(ip => !ip.includes(":")))
    .map(([name]) => ({value:name, label:name})));
  const range = $derived(devices.some(d => d.value === device) && aliasRange(device, startIp, count));
  const present = $derived(new Set(info?.interfaces?.[device] ?? []));
  let copied = $state("");

  async function copyCommand(command: string) {
    try {
      await navigator.clipboard.writeText(command);
      copied = command;
    } catch {
      copied = "failed";
    }
  }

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
    if (id && s.peers[id]?.interfaces) void s.send({type:"refreshInterfaces", id});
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
        const wasEnabled = s.enabled;
        targets[id] = {
          weight: initial ? initial.weight : 1,
          location: location.trim(),
          sourceIps: sourceIps.length ? [...sourceIps] : undefined,
        };
        s.save();
        if (s.enabled && !wasEnabled) void s.inspect();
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
    <h3>Source IPs</h3>
    {#if interfaces.length || sourceIps.length}
      <small>{sourceIps.length === 0 ? "Default routing. Select an interface or individual IPs to override it."
        : sourceIps.length === 1 ? "All virtual users will use the selected IP."
        : "Each virtual user keeps one randomly selected IP for the whole session."}</small>
      <div class="sources">
        {#each interfaces as [name, ips] (name)}
          {@const picked = ips.filter(ip => selectedIps.has(ip)).length}
          <details class="interface" open>
            <summary>
              <input type="checkbox" aria-label={"Select all IPs on " + name}
                checked={picked === ips.length} indeterminate={picked > 0 && picked < ips.length}
                onchange={e => selectIps(ips, e.currentTarget.checked)}/>
              <strong>{name}</strong>
              <small>{picked} / {ips.length} selected</small>
            </summary>
            {#each ips as ip (ip)}
              <label class="address"><input type="checkbox" checked={selectedIps.has(ip)}
                onchange={e => selectIps([ip], e.currentTarget.checked)}/>{ip}</label>
            {/each}
          </details>
        {/each}
      </div>
      {#if sourceIps.length}
        {#if sourceIps.some(ip => ip.includes(":")) && sourceIps.some(ip => !ip.includes(":"))}
          <p>With both IPv4 and IPv6 selected, each destination must support both.</p>
        {/if}
        <button type="button" onclick={() => sourceIps = []}>Use default routing</button>
      {/if}
    {:else}
      <small>Using default routing. This generator has reported no source IPs.</small>
    {/if}
    {#if s.peers[id]?.interfaces}
      <button type="button" onclick={() => s.send({type:"refreshInterfaces", id})}>Refresh IPs</button>
      {#if devices.length && (info?.os === "macos" || info?.os === "linux")}
        <details>
          <summary>Set up temporary IPv4 addresses</summary>
          <p>Reserve a static range in the interface subnet outside the DHCP pool. The helper checks only for addresses already on this machine.</p>
          <label>Interface <Dropdown bind:value={device} aria-label="Parent interface" placeholder="Choose interface" options={devices}/></label>
          <label>Starting IPv4 <input bind:value={startIp} placeholder="192.0.2.10" /></label>
          <label>Number of IPs <input type="number" min="1" max="1024" bind:value={count} /></label>
          {#if range}
            {@const plan = range}
            <p>{startIp} – {plan.ips[plan.ips.length - 1]}</p>
            {#if plan.ips.every(ip => present.has(ip))}
              <button type="button" onclick={() => selectIps(plan.ips, true)}>Select range</button>
            {:else if plan.ips.some(ip => interfaces.some(([, ips]) => ips.includes(ip)))}
              <small role="alert">This range overlaps assigned IPs. Choose a free range.</small>
            {:else}
              <p>Run on {id}, then refresh IPs and select the range. Keep the helper open until the test ends. Press Ctrl-C to remove the aliases.</p>
              <code>{plan.command}</code>
              <button type="button" onclick={() => copyCommand(plan.command)}>{copied === plan.command ? "Copied" : "Copy command"}</button>
              {#if copied === "failed"}<small>Copy the command above manually.</small>{/if}
            {/if}
          {:else if device && startIp}
            <small role="alert">Use a valid IPv4 address, a supported interface name and 1–1024 IPs.</small>
          {/if}
        </details>
      {/if}
    {/if}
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
  details { margin:12px 0 }
  summary { cursor:pointer }
  code { display:block; overflow-wrap:anywhere; margin:8px 0; user-select:text }
  .sources { max-height:14em; overflow:auto; margin:8px 0; border:1px solid var(--line); border-radius:6px; padding:0 10px }
  .sources label { grid-template-columns:auto minmax(0,1fr); overflow-wrap:anywhere; cursor:pointer }
  .interface { margin:9px 0 }
  .interface summary { overflow-wrap:anywhere }
  .interface summary input { margin:0 7px 0 4px; vertical-align:middle; cursor:pointer }
  .interface summary small { float:right; margin-left:8px }
  .sources .address { padding-left:42px; font-family:monospace }
  textarea { min-width:0; resize:vertical; padding:6px; font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:6px }
  .actions small { margin-right:auto; align-self:center }
  input { min-width:0; margin:0 }
  input[type=checkbox] { justify-self:start }
  p, small { color:var(--dim); overflow-wrap:anywhere }

  [role=alert] { color:var(--bad) }
  .actions { display:flex; gap:8px; justify-content:flex-end; padding-top:16px; border-top:1px solid var(--line); margin-top:20px }
</style>
