<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  type Target = {
    id: string;
    source: string;
    address: string;
    via: string;
    credential: string;
    intervalSeconds: number;
    preset: string;
    include: string[];
    exclude: string[];
  };
  type Config = { configurations: Record<string, Target[]>; tests: Record<string, string[]> };
  let { path, test }: { path: string; test: string } = $props();
  let dialog: HTMLDialogElement;
  let config = $state<Config>({ configurations: {}, tests: {} });
  let original = $state(""),
    group = $state(""),
    name = $state(""),
    index = $state(0),
    error = $state(""),
    status = $state(""),
    busy = $state(false);
  let useLocalIdentity = $state(false);
  let token = $state(""),
    user = $state(""),
    key = $state(""),
    knownHosts = $state(""),
    agentUrl = $state(""),
    agentToken = $state(""),
    caPem = $state("");
  let discovered = $state<Record<string, number>>({});
  const active = $derived(config.tests[test] ?? []);
  const targets = $derived(config.configurations[group] ?? []);
  const target = $derived(targets[index]);
  function reset() {
    useLocalIdentity = false;
    token = user = key = knownHosts = agentToken = agentUrl = caPem = status = error = "";
    discovered = {};
  }
  function select(g: string, i = 0) {
    group = g;
    index = i;
    reset();
  }
  function add() {
    targets.push({
      id: "",
      source: "prometheus",
      address: "",
      via: "",
      credential: "",
      intervalSeconds: 5,
      preset: "default",
      include: [],
      exclude: [],
    });
    select(group, targets.length - 1);
  }
  function create() {
    const g = name.trim();
    if (!g || g in config.configurations) {
      error = "Choose a new configuration name.";
      return;
    }
    config.configurations[g] = [];
    config.tests[test] = [...active, g];
    select(g);
    name = "";
    add();
  }
  async function open() {
    reset();
    dialog.showModal();
    busy = true;
    try {
      original = await invoke<string>("monitoring_settings", { path });
      const raw: Config = JSON.parse(original || '{"configurations":{},"tests":{}}');
      for (const list of Object.values(raw.configurations))
        for (const t of list) {
          t.intervalSeconds ??= 5;
          t.preset ??= "default";
          t.via ??= "";
          t.credential ??= "";
          t.include ??= [];
          t.exclude ??= [];
        }
      config = raw;
      select(active[0] ?? Object.keys(config.configurations)[0] ?? "");
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  async function save() {
    error = "";
    for (const list of Object.values(config.configurations)) {
      for (const t of list)
        if (
          !t.id.trim() ||
          !t.address.trim() ||
          !Number.isInteger(t.intervalSeconds) ||
          t.intervalSeconds < 1 ||
          t.intervalSeconds > 3600 ||
          t.credential.startsWith("agent:")
        ) {
          error =
            "Give each target a name, destination and interval between 1 and 3600 seconds. The agent: prefix is reserved.";
          return;
        }
    }
    busy = true;
    try {
      await invoke("monitoring_settings", {
        path,
        expected: original || null,
        text: JSON.stringify(config, null, 2) + "\n",
      });
      dialog.close();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  async function setup(action: string, input: unknown) {
    error = status = "";
    busy = true;
    try {
      const result = await invoke<Record<string, number>>("monitoring_setup", { path, action, input });
      if (action === "discover") {
        discovered = result;
        status = "Available metrics or groups · " + Object.keys(result).length;
      } else {
        reset();
        status = "Credential updated in the system store.";
      }
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  function toggle(metric: string, checked: boolean) {
    const change = (list: string[], add: boolean) => [
      ...list.filter((m) => m !== metric),
      ...(add ? [metric] : []),
    ];
    target.include = change(target.include, checked);
    target.exclude = change(target.exclude, !checked);
  }
  const defaults = [
    "node_cpu_seconds_total",
    "node_memory_MemTotal_bytes",
    "node_memory_MemAvailable_bytes",
    "node_network_receive_bytes_total",
    "node_network_transmit_bytes_total",
    "node_disk_read_bytes_total",
    "node_disk_written_bytes_total",
    "process_cpu_usage",
    "system_cpu_usage",
    "jvm_memory_used_bytes",
    "jvm_memory_max_bytes",
    "process_resident_memory_bytes",
    "process_cpu_seconds_total",
    "http_server_requests_seconds_count",
    "http_server_requests_seconds_sum",
    "jvm_gc_pause_seconds_sum",
    "jvm_gc_pause_seconds_count",
  ];
  function picked(m: string) {
    return (
      !target.exclude.includes(m) &&
      (target.include.includes(m) ||
        target.preset === "all" ||
        (target.preset !== "custom" && (m.startsWith("linux_") || defaults.includes(m))))
    );
  }
</script>

<button type="button" disabled={!test} onclick={open}>Configure monitoring…</button>
<dialog
  bind:this={dialog}
  onclose={reset}
  aria-label="System monitoring"
  onkeydown={(e) => {
    if (e.key === "Enter" && e.target instanceof HTMLInputElement) e.preventDefault();
  }}
>
  <header>
    <h2>System monitoring</h2>
    <button type="button" onclick={() => dialog.close()}>Close</button>
  </header>
  <p>
    Select configurations for <strong>{test}</strong>. Editing a configuration affects every test that uses
    it.
  </p>
  <fieldset disabled={busy}>
    <div class="columns">
      <aside>
        {#each Object.keys(config.configurations) as g}
          <div class="pair">
            <input
              type="checkbox"
              aria-label={"Use " + g}
              checked={active.includes(g)}
              onchange={(e) =>
                (config.tests[test] = e.currentTarget.checked
                  ? [...active, g]
                  : active.filter((n) => n !== g))}
            /><button type="button" aria-pressed={g === group} onclick={() => select(g)}>{g}</button>
          </div>
        {/each}
        <label>New configuration<input bind:value={name} placeholder="Acceptance" /></label>
        <button type="button" onclick={create}>Create configuration</button>
      </aside>
      <section>
        {#if group}
          <div class="pair">
            <select
              aria-label="Target"
              value={index}
              onchange={(e) => select(group, Number(e.currentTarget.value))}
              >{#each targets as t, i}<option value={i}>{t.id || "New target"}</option>{/each}</select
            >
            <button type="button" onclick={add}>Add target</button>
            {#if target}<button
                type="button"
                onclick={() => {
                  targets.splice(index, 1);
                  select(group);
                }}>Remove</button
              >{/if}
          </div>
          {#if target}
            <div class="pair">
              <label>Logical name<input bind:value={target.id} placeholder="checkout-api" /></label>
              <label
                >Source<select
                  bind:value={target.source}
                  onchange={() => {
                    reset();
                    target.credential = "";
                    target.include = [];
                    target.exclude = [];
                  }}
                  ><option value="prometheus">Prometheus</option><option value="ssh">Linux over SSH</option></select
                ></label
              >
            </div>
            <label
              >{target.source !== "prometheus" ? "Host" : "Metrics URL"}<input
                bind:value={target.address}
                placeholder={target.source !== "prometheus"
                  ? "db.example.net"
                  : "https://app.example/actuator/prometheus"}
                oninput={reset}
              /></label
            >
            <div class="pair">
              <label
                >Collect via<input placeholder="controller" bind:value={target.via} oninput={reset} /></label
              >
              <label
                >Poll interval (s)<input
                  type="number"
                  min="1"
                  max="3600"
                  bind:value={target.intervalSeconds}
                /></label
              >
            </div>
            {#if target.via && target.via !== "controller"}
              <details>
                <summary>Connection to {target.via}</summary>
                <label
                  >Verified collector URL<input
                    bind:value={agentUrl}
                    placeholder="wss://agent.example:7358"
                  /></label
                >
                <label
                  >Private CA certificate (optional PEM)<textarea bind:value={caPem} spellcheck={false}
                  ></textarea></label
                >
                <label
                  >Collector token<input type="password" autocomplete="off" bind:value={agentToken} /></label
                >
                <button
                  type="button"
                  disabled={!agentUrl.startsWith("wss://") || !agentToken}
                  onclick={() =>
                    setup("credential", {
                      name: "agent:" + target.via,
                      value: { url: agentUrl, token: agentToken, caPem: caPem || undefined },
                    })}>Store connection</button
                >
              </details>
            {/if}
            <label
              >Credential reference<input
                placeholder={target.source === "ssh" ? "linux-read" : "Optional"}
                bind:value={target.credential}
                oninput={reset}
              /></label
            >
            {#if target.credential && !target.credential.startsWith("agent:")}
              <details>
                <summary>Manage {target.credential}</summary>
                <p>
                  Stored separately for this project, destination and collector. Changes here apply
                  immediately.
                </p>
                {#if target.source !== "prometheus"}
                  <label>SSH user<input bind:value={user} /></label>
                  {#if !target.via || target.via === "controller"}<label class="local"
                      ><input type="checkbox" bind:checked={useLocalIdentity} />Use controller SSH identity
                      and known hosts</label
                    >{/if}
                  {#if !useLocalIdentity}<label
                      >Unencrypted private key<textarea bind:value={key} autocomplete="off" spellcheck={false}
                      ></textarea></label
                    >
                    <label
                      >Verified known_hosts entry<textarea bind:value={knownHosts} spellcheck={false}
                      ></textarea></label
                    >{/if}
                {:else}<label
                    >Bearer token<input type="password" autocomplete="off" bind:value={token} /></label
                  >{/if}
                <div class="pair">
                  <button
                    type="button"
                    disabled={!target.address ||
                      (target.source !== "prometheus"
                        ? !user || (!useLocalIdentity && (!key || !knownHosts))
                        : !token)}
                    onclick={() =>
                      setup("credential", {
                        name: target.credential,
                        value: {
                          address: target.address,
                          via: target.via,
                          ...(target.source !== "prometheus"
                            ? useLocalIdentity
                              ? { user, useLocalIdentity }
                              : { key, user, knownHosts }
                            : { token }),
                        },
                      })}>Store credential</button
                  >
                  <button
                    type="button"
                    onclick={() => setup("credential", { name: target.credential, value: null })}
                    >Delete credential</button
                  >
                </div>
              </details>
            {/if}
            <div class="pair">
              <label
                >Selection<select bind:value={target.preset}
                  ><option value="default">Common metrics</option><option value="custom">Selected only</option
                  ><option value="all">All available</option></select
                ></label
              >
              <button type="button" disabled={!target.address} onclick={() => setup("discover", target)}
                >Discover metrics</button
              >
            </div>
            {#if Object.keys(discovered).length}
              <div class="metrics">
                {#each Object.entries(discovered) as [metric, n]}
                  <label
                    ><input
                      type="checkbox"
                      checked={picked(metric)}
                      onchange={(e) => toggle(metric, e.currentTarget.checked)}
                    />{metric} ({n})</label
                  >
                {/each}
              </div>
            {:else if target.include.length || target.exclude.length}<small
                >{target.include.length} included · {target.exclude.length} excluded</small
              >{/if}
          {/if}
        {:else}<p>Create a configuration to add your first monitoring target.</p>{/if}
      </section>
    </div>
  </fieldset>
  {#if error}<p class="bad" role="alert">{error}</p>{/if}
  <footer>
    <span role="status">{busy ? "Working…" : status}</span><button
      type="button"
      class="primary"
      disabled={busy}
      onclick={save}>Save monitoring</button
    >
  </footer>
</dialog>

<style>
  .local {
    display: flex;
    align-items: center;
  }
  dialog {
    width: min(780px, 90vw);
    max-height: 86vh;
    overflow: auto;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 20px;
  }
  dialog::backdrop {
    background: #0006;
  }
  header,
  footer,
  .pair {
    display: flex;
    align-items: center;
    gap: 10px;
    justify-content: space-between;
  }
  footer {
    margin-top: 16px;
  }
  h2 {
    font-size: 17px;
    margin: 0;
  }
  fieldset {
    border: 0;
    padding: 0;
    min-width: 0;
  }
  .columns {
    display: grid;
    grid-template-columns: minmax(150px, 1fr) minmax(0, 2.4fr);
    gap: 20px;
  }
  aside {
    border-right: 1px solid var(--line);
    padding-right: 14px;
  }
  aside button,
  select,
  label {
    min-width: 0;
    flex: 1;
  }
  aside button {
    overflow-wrap: anywhere;
  }
  button[aria-pressed="true"] {
    border-color: #408fdd;
    background: #408fdd22;
  }
  label {
    display: grid;
    gap: 4px;
    margin: 9px 0;
  }
  input:not([type="checkbox"]),
  textarea,
  select {
    min-width: 0;
    background: var(--bg);
    color: inherit;
    border: 1px solid var(--line);
    border-radius: 5px;
    font: inherit;
    padding: 6px;
  }
  details {
    margin: 8px 0;
  }
  summary {
    cursor: pointer;
  }
  .metrics {
    overflow: auto;
    max-height: 200px;
  }
  .metrics label {
    display: flex;
    align-items: center;
    overflow-wrap: anywhere;
  }
  .pair {
    margin: 5px 0;
  }
  p {
    line-height: 1.5;
  }
  @media (max-width: 650px) {
    .columns {
      display: block;
    }
    aside {
      border: 0;
    }
    .pair {
      flex-wrap: wrap;
    }
  }
</style>
