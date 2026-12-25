<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { GeneratorSession } from "./generators.svelte";
  import {
    settings,
    machines,
    machine,
    editMachine,
    selectMachine,
    enabled,
    picked,
    named,
    toggle,
    selectDevices,
    setLimits,
    limitMetrics,
    limitConditions,
    limitCondition,
    withCondition,
    type Limit,
    type LimitCondition,
    type Machine,
    type Config,
    type Discovery,
  } from "./monitoring-setup";
  let {
    path,
    test,
    session,
    saving = $bindable(false),
  }: { path: string; test: string; session: GeneratorSession; saving?: boolean } = $props();
  let config = $state<Config>(settings("")),
    original = "",
    loaded = $state(false);
  let manager: HTMLDialogElement;
  let dialog: HTMLDialogElement;
  let step = $state(0),
    editing = $state<Machine>(),
    t = $state(machine()),
    busy = $state(false),
    error = $state(""),
    message = $state("");
  let found = $state<Discovery>({}),
    filter = $state(""),
    user = $state(""),
    password = $state(""),
    key = $state(""),
    hosts = $state(""),
    token = $state(""),
    authMode = $state("local");
  let other = $state(false),
    reuseCollector = $state(false);
  let agentUrl = $state(""),
    agentToken = $state(""),
    ca = $state(""),
    manual = $state(false),
    remove = $state(false);
  const list = $derived(machines(config));
  const limits = $derived(config.limits?.[test] ?? []);
  const limitable = $derived(list.filter((m) => enabled(config, test, m)));
  const count = $derived(list.filter((m) => enabled(config, test, m)).length);
  const remote = $derived(!!t.via && t.via !== "controller");
  const generators = $derived(
    [
      ...new Set([
        ...Object.keys(session.peers),
        ...Object.keys(session.known),
        ...Object.keys(session.options.targets),
        ...(remote && !other ? [t.via] : []),
      ]),
    ]
      .filter((id) => id !== "controller")
      .sort(),
  );
  const connection = $derived((session.peers[t.via] ?? session.known[t.via])?.connection);
  const endpoint = $derived(
    session.settings.outgoing.find(
      (e) => e.label === connection && e.url.startsWith("wss://") && !e.insecure && !e.proxy,
    ),
  );
  const names: Record<string, string> = {
    linux_cpu: "CPU",
    linux_memory: "Memory",
    linux_network: "Network interfaces",
    linux_disk: "Disk devices",
    linux_filesystem: "Disk space",
    linux_load: "Load average",
    linux_paging: "Swap activity",
    linux_process: "Processes",
    linux_tcp: "TCP connections",
  };
  const metrics = $derived(Object.keys(found).sort());
  const chosen = $derived(metrics.filter((m) => picked(t, m)));
  const search = $derived(filter.trim().toLowerCase());
  function devices(m: string) {
    const info = found[m];
    if (typeof info === "number") return undefined;
    // Keep a chosen process in the list while it is not running.
    if (info && named(m)) return [...new Set([...info.devices, ...(t.devices[m] ?? [])])].sort();
    return info?.devices;
  }
  function matches(m: string) {
    return (m + " " + (names[m] ?? "")).toLowerCase().includes(search);
  }
  function selected(m: string, id: string) {
    return picked(t, m) && (t.devices[m]?.includes(id) ?? true);
  }
  function updateDevice(m: string, id: string, on: boolean) {
    const set = new Set(picked(t, m) ? (t.devices[m] ?? devices(m)) : []);
    if (on) set.add(id);
    else set.delete(id);
    selectDevices(t, m, [...set]);
  }
  onMount(() => {
    void read();
  });
  async function read() {
    try {
      original = await invoke<string>("monitoring_settings", { path });
      config = settings(original);
      loaded = true;
      error = "";
    } catch (e) {
      error = String(e);
    }
  }
  async function write(next: Config) {
    error = "";
    saving = true;
    try {
      const text = JSON.stringify(next, null, 2) + "\n";
      await invoke("monitoring_settings", { path, expected: original || null, text });
      original = text;
      config = next;
      return true;
    } catch (e) {
      error = String(e);
      return false;
    } finally {
      saving = false;
    }
  }
  async function choose(m: Machine, on: boolean) {
    const next = settings(original);
    selectMachine(next, test, m, on);
    await write(next);
  }
  async function changeLimits(rules: Limit[]) {
    const next = settings(original);
    setLimits(next, test, rules);
    await write(next);
  }
  function changeLimit(index: number, rule: Limit) {
    void changeLimits(limits.map((l, i) => (i === index ? rule : l)));
  }
  function metricsOf(id: string) {
    const source = list.find((m) => m.target.id === id)?.target.source;
    return Object.entries(limitMetrics).filter(([, m]) => !source || m.sources.includes(source));
  }
  function clearSecrets() {
    user = password = key = hosts = token = agentUrl = agentToken = ca = "";
    manual = false;
  }
  function open(m?: Machine) {
    clearSecrets();
    other = false;
    reuseCollector = !!m;
    editing = m;
    t = m ? structuredClone($state.snapshot(m.target)) : machine();
    authMode = t.credential ? "stored" : remote ? "key" : "local";
    step = 1;
    error = message = filter = "";
    found = {};
    remove = false;
    dialog.showModal();
  }
  function changeCollector() {
    clearSecrets();
    reuseCollector = false;
    authMode = remote || other ? "key" : "local";
    found = {};
    message = error = "";
  }
  async function store(name: string, value: unknown) {
    await invoke("monitoring_setup", { path, action: "credential", input: { name, value } });
  }
  async function forget() {
    busy = true;
    error = "";
    try {
      await store(t.credential, null);
      authMode = remote || other ? "key" : "local";
      message = "Credential removed.";
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  async function discover() {
    error = message = "";
    busy = true;
    try {
      t.address = t.address.trim();
      t.credential = t.credential.trim();
      if (
        !t.address ||
        !Number.isInteger(t.intervalSeconds) ||
        t.intervalSeconds < 1 ||
        t.intervalSeconds > 3600
      )
        throw Error("Enter a destination and an interval between 1 and 3600 seconds.");
      if (t.credential.startsWith("agent:")) throw Error("The agent: prefix is reserved.");
      if (other && (!remote || !t.via.trim() || t.via === "local"))
        throw Error("Enter the monitoring agent ID.");
      const ssh = t.source === "ssh";
      if (ssh) {
        if (!t.credential) throw Error("Enter an SSH credential name.");
        if (authMode !== "stored") {
          user = user.trim();
          if (!user) throw Error("Enter the SSH username you use to sign in to this server.");
          if (!/^[a-zA-Z0-9._-]+$/.test(user)) throw Error("Enter just the SSH username, without the host.");
          if (authMode === "local" && (remote || other))
            throw Error("Local keys require controller collection.");
          if (authMode === "password" && !password) throw Error("Enter the SSH password.");
          if (authMode === "password" && remote && !hosts.trim())
            throw Error("Paste the verified known_hosts entry for the remote collector.");
          if (authMode === "key") {
            if (!/^-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----/.test(key.trim()))
              throw Error("Paste the complete unencrypted private key, including the BEGIN and END lines.");
            if (!hosts.trim()) throw Error("Paste the verified known_hosts entry for this host.");
          }
        }
      }
      if (remote) {
        if (manual) {
          if (!agentUrl.startsWith("wss://") || !agentToken)
            throw Error("Enter a verified WSS URL and collector token.");
          await store("agent:" + t.via, { url: agentUrl, token: agentToken, caPem: ca || undefined });
        } else if (endpoint && !other && !reuseCollector) {
          const auth = endpoint.shared ? session.settings.shared : endpoint.token;
          if (!auth) throw Error("The selected generator needs an access token.");
          await store("agent:" + t.via, { url: endpoint.url, token: auth });
        }
      }
      if (ssh ? authMode !== "stored" : !!token) {
        const name = t.credential.replace(/^controller-ssh:/, "");
        if (!name || name.startsWith("agent:")) throw Error("Choose another credential name.");
        const identity = ssh && authMode === "local";
        const reference = identity ? "controller-ssh:" + name : name;
        const auth = !ssh
          ? { token }
          : identity
            ? { user, useLocalIdentity: true }
            : authMode === "password"
              ? { user, password, knownHosts: hosts.trim() || undefined }
              : { user, key: key.trim().replace(/\r\n/g, "\n") + "\n", knownHosts: hosts.trim() };
        await store(reference, { address: t.address, via: t.via, ...auth });
        t.credential = reference;
        if (ssh) authMode = "stored";
      }
      clearSecrets();
      reuseCollector = true;
      found = await invoke<Discovery>("monitoring_setup", { path, action: "discover", input: t });
      filter = "";
      step = 3;
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
  async function save(deleting = false) {
    const next = settings(original);
    editMachine(next, test, editing, deleting ? undefined : $state.snapshot(t));
    if (await write(next)) dialog.close();
  }
  function next() {
    t.id = t.id.trim();
    error = message = "";
    if (
      !t.id ||
      new TextEncoder().encode(t.id).length > 128 ||
      list.some((m) => m.target.id === t.id && (m.group !== editing?.group || m.index !== editing.index))
    ) {
      error = "Choose a unique machine name of up to 128 bytes.";
      return;
    }
    if (t.source === "ssh" && !t.credential) t.credential = t.id + "-ssh";
    step = 2;
  }
</script>

<div class="setup">
  <button type="button" aria-haspopup="dialog" disabled={!test || saving} onclick={() => manager.showModal()}>
    Set up monitoring
  </button>
  <span class="dim" aria-live="polite">
    {loaded
      ? count + (count === 1 ? " server selected" : " servers selected")
      : error
        ? "Unavailable"
        : "Loading…"}
  </span>
</div>
<dialog
  bind:this={manager}
  aria-label="System monitoring"
  oncancel={(e) => {
    if (saving) e.preventDefault();
  }}
>
  <header>
    <h2>System monitoring</h2>
    <button type="button" disabled={!loaded || saving} onclick={() => open()}>Add machine</button>
  </header>
  <div class="scroll">
    {#if loaded && !list.length}<span class="dim">Add a machine to monitor during {test}.</span>{/if}
    {#each list as m}
      <div class="machine">
        <label class="check"
          ><input
            type="checkbox"
            disabled={saving || !test}
            checked={!!enabled(config, test, m)}
            onchange={(e) => choose(m, e.currentTarget.checked)}
          />
          <b>{m.target.id}</b></label
        >
        <small class="dim"
          >{m.target.source === "ssh" ? "SSH" : "Spring Boot"} · {m.target.address} · {m.target
            .intervalSeconds}s · {m.target.via || "Controller"}</small
        >
        <button type="button" disabled={saving || !test} onclick={() => open(m)}>Edit</button>
      </div>
    {/each}
  </div>
  {#if limitable.length || limits.length}
    <section class="limits" aria-label="Limits">
      <header>
        <h3>Limits for {test}</h3>
        <button
          type="button"
          disabled={saving || !limitable.length}
          onclick={() =>
            changeLimits([...limits, { machine: limitable[0].target.id, metric: "cpu", statistic: "avg", lte: 80 }])}
          >Add limit</button
        >
      </header>
      {#if !limits.length}<span class="dim">The test fails when a server exceeds a limit.</span>{/if}
      {#each limits as rule, i}
        {@const metric = limitMetrics[rule.metric]}
        {@const condition = limitCondition(rule)}
        <fieldset class="limit" disabled={saving}>
          <select
            aria-label="Machine"
            value={rule.machine}
            onchange={(e) => {
              const machine = e.currentTarget.value;
              const metrics = metricsOf(machine).map(([name]) => name);
              const { device, ...rest } = rule;
              changeLimit(
                i,
                metrics.includes(rule.metric) ? { ...rule, machine } : { ...rest, machine, metric: metrics[0] },
              );
            }}
          >
            {#each [...new Set([...limitable.map((m) => m.target.id), rule.machine])] as id}<option value={id}
                >{id}</option
              >{/each}
          </select>
          <select
            aria-label="Statistic"
            value={rule.statistic ?? "avg"}
            onchange={(e) => changeLimit(i, { ...rule, statistic: e.currentTarget.value as "avg" | "max" })}
          >
            <option value="avg">Average</option><option value="max">Maximum</option>
          </select>
          <select
            aria-label="Metric"
            value={rule.metric}
            onchange={(e) => {
              const { device, ...rest } = rule;
              changeLimit(i, { ...rest, metric: e.currentTarget.value });
            }}
          >
            {#each metricsOf(rule.machine) as [name, m]}<option value={name}>{m.label}</option>{/each}
            {#if !metric}<option value={rule.metric}>{rule.metric}</option>{/if}
          </select>
          {#if metric?.device}<input
              aria-label="Device"
              placeholder={"Every " + metric.device}
              value={rule.device ?? ""}
              onchange={(e) => {
                const { device, ...rest } = rule;
                const name = e.currentTarget.value.trim();
                changeLimit(i, name ? { ...rest, device: name } : rest);
              }}
            />{/if}
          <select
            aria-label="Condition"
            value={condition}
            onchange={(e) =>
              changeLimit(i, withCondition(rule, e.currentTarget.value as LimitCondition, rule[condition] ?? 80))}
          >
            {#each Object.entries(limitConditions) as [key, sign]}<option value={key}>{sign}</option>{/each}
          </select>
          <input
            class="number"
            type="number"
            min="0"
            step="any"
            aria-label="Limit"
            value={rule[condition]}
            onchange={(e) => {
              const value = e.currentTarget.valueAsNumber;
              if (Number.isFinite(value) && value >= 0) changeLimit(i, withCondition(rule, condition, value));
              else e.currentTarget.value = String(rule[condition] ?? "");
            }}
          />
          <span class="dim">{metric?.unit}</span>
          <button
            type="button"
            aria-label="Remove limit"
            title="Remove limit"
            onclick={() => changeLimits(limits.filter((_, n) => n !== i))}>×</button
          >
        </fieldset>
      {/each}
    </section>
  {/if}
  {#if error && !step}<div role="alert">
      {error} <button type="button" onclick={read}>Reload</button>
    </div>{/if}
  <footer>
    <span class="dim">{count} selected for {test}</span>
    <button type="button" class="primary" disabled={saving} onclick={() => manager.close()}>Done</button>
  </footer>
</dialog>
<dialog
  bind:this={dialog}
  aria-label="Monitoring machine"
  oncancel={(e) => {
    if (busy || saving) e.preventDefault();
  }}
  onclose={() => {
    step = 0;
    clearSecrets();
    error = "";
  }}
  onkeydown={(e) => {
    if (e.key === "Enter" && e.target instanceof HTMLInputElement) e.preventDefault();
  }}
>
  <header>
    <h2>{editing ? "Edit machine" : "Add machine"}</h2>
    <button type="button" disabled={busy || saving} onclick={() => dialog.close()}>Cancel</button>
  </header>
  <ol>
    {#each ["Name & type", "Connect", "Select metrics"] as title, i}<li
        class:active={step === i + 1}
        aria-current={step === i + 1 ? "step" : undefined}
      >
        <b>{i + 1}</b>
        {title}
      </li>{/each}
  </ol>
  {#key step}<div class="scroll">
      <fieldset disabled={busy || saving}>
        {#if step === 1}
          <label>Machine name<input bind:value={t.id} placeholder="web-server" /></label>
          <div class="pair">
            {#each ["ssh", "prometheus"] as source}
              <button
                type="button"
                class="source"
                aria-pressed={t.source === source}
                onclick={() => {
                  if (t.source !== source) {
                    other = false;
                    t = { ...machine(), id: t.id, source };
                    changeCollector();
                  }
                }}
              >
                <strong>{source === "ssh" ? "Linux over SSH" : "Spring Boot"}</strong>
                <small
                  >{source === "ssh"
                    ? "CPU, memory, disks and network interfaces"
                    : "Actuator metrics, or any endpoint in Prometheus format"}</small
                >
              </button>{/each}
          </div>
          {#if editing}
            <p class="dim">Changes apply to every test using this machine.</p>
            {#if remove}<div class="machine">
                Remove from all tests?<button type="button" onclick={() => save(true)}>Confirm removal</button
                >
              </div>
            {:else}<button type="button" onclick={() => (remove = true)}>Remove machine…</button>{/if}
          {/if}
        {:else if step === 2}
          <label
            >{t.source === "ssh" ? "Host" : "Metrics URL"}<input
              bind:value={t.address}
              placeholder={t.source === "ssh"
                ? "server.example.com:22"
                : "https://app.example/actuator/prometheus"}
            /></label
          >
          <div class="pair">
            <label
              >Collect via<Dropdown
                aria-label="Collect via"
                value={other ? "@manual" : t.via}
                options={[
                  { value: t.via === "controller" ? "controller" : "", label: "Controller (local)" },
                  ...generators.map((id) => ({
                    value: id,
                    label: id + " · " + (session.peers[id] ? "Online" : "Offline"),
                  })),
                  { value: "@manual", label: "Other monitoring agent…" },
                ]}
                onchange={(value) => {
                  other = value === "@manual";
                  t.via = other ? "" : value;
                  changeCollector();
                  manual = other;
                }}
              /></label
            >
            <label
              >Poll interval (seconds)<input
                type="number"
                min="1"
                max="3600"
                bind:value={t.intervalSeconds}
              /></label
            >
          </div>
          {#if other}<label>Agent ID<input bind:value={t.via} /></label>{/if}
          {#if remote || other}
            <small class="dim">Load generators require --monitoring and a verified TLS listener.</small>
            <label class="check"
              ><input type="checkbox" bind:checked={manual} />Override collector connection</label
            >
            {#if manual}
              <label>Collector URL<input placeholder="wss://generator.example" bind:value={agentUrl} /></label
              >
              <label>Collector token<input type="password" bind:value={agentToken} /></label>
              <label>Private CA certificate (optional)<textarea bind:value={ca}></textarea></label>
            {:else}<small class="dim"
                >{endpoint && !other && !reuseCollector
                  ? "Use verified WSS connection " + endpoint.label
                  : "Uses a stored collector connection. For incoming or unverified generators, provide a verified WSS endpoint."}</small
              >{/if}
          {/if}
          {#if t.source === "ssh"}
            <label class="check"
              ><input
                type="checkbox"
                checked={authMode === "stored"}
                onchange={(e) => {
                  authMode = e.currentTarget.checked ? "stored" : remote || other ? "key" : "local";
                  key = password = hosts = error = message = "";
                  if (authMode === "stored" && editing) t.credential = editing.target.credential;
                  else if (authMode !== "stored") t.credential = t.credential.replace(/^controller-ssh:/, "");
                }}
              />Use saved SSH credential</label
            >
            {#if authMode === "stored"}
              <label
                >Credential name<input bind:value={t.credential} placeholder="Saved credential name" /></label
              >
              <small class="dim"
                >{t.credential.startsWith("controller-ssh:")
                  ? "Uses the saved username and the controller’s default SSH keys."
                  : "Reuses an existing credential for this project, host and collector."} Clear the checkbox to
                change the login.</small
              >
            {:else}
              <div class="pair">
                <label
                  >SSH authentication
                  <Dropdown
                    aria-label="SSH authentication"
                    value={authMode}
                    options={[
                      { value: "password", label: "Username and password" },
                      { value: "key", label: "Explicit private key" },
                      ...(!remote && !other
                        ? [{ value: "local", label: "Machine defaults (SSH keys)" }]
                        : []),
                    ]}
                    onchange={(value) => {
                      authMode = value;
                      key = password = hosts = error = message = "";
                    }}
                  />
                </label>
                <label
                  >SSH user<input
                    bind:value={user}
                    required
                    placeholder="Username on the server"
                    autocapitalize="off"
                    spellcheck="false"
                  /></label
                >
              </div>
              {#if authMode === "local"}
                <small class="dim"
                  >Uses the controller’s default OpenSSH keys or SSH agent and known_hosts. The server must
                  trust your public key. SSH config files are ignored.</small
                >
              {:else}
                {#if authMode === "password"}
                  <label
                    >SSH password<input
                      type="password"
                      bind:value={password}
                      autocomplete="off"
                      required
                    /></label
                  >
                {:else}
                  <label
                    >Unencrypted SSH private key<textarea
                      rows="4"
                      spellcheck="false"
                      autocomplete="off"
                      bind:value={key}
                      placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
                    ></textarea></label
                  >
                {/if}
                {#if authMode === "key" || remote || other}
                  <label
                    >Verified server entry from known_hosts<textarea
                      rows="2"
                      spellcheck="false"
                      autocomplete="off"
                      bind:value={hosts}
                      placeholder="hostname ssh-ed25519 …"
                    ></textarea></label
                  >
                {:else}
                  <small class="dim">The controller must already trust the server in known_hosts.</small>
                {/if}
                <small class="dim"
                  >The system credential store keeps the {authMode === "key" ? "key" : "password"} outside the project.{remote ||
                  other
                    ? " The selected collector receives this credential over TLS."
                    : ""}</small
                >
              {/if}
              <label>Save as<input bind:value={t.credential} placeholder="Credential name" /></label>
              <small class="dim"
                >Discovery immediately saves or replaces this {authMode === "local"
                  ? "approval without copying your keys"
                  : "credential"}, even if you cancel later.</small
              >
            {/if}
          {:else}
            <label
              >Credential name (optional)<input
                bind:value={t.credential}
                placeholder="Stored credential"
              /></label
            >
            {#if t.credential}<label
                >Bearer token<input
                  type="password"
                  bind:value={token}
                  placeholder="Leave blank to reuse"
                /></label
              >
              <small class="dim">Discovery saves new tokens in the system credential store immediately.</small
              >
            {/if}
          {/if}
          {#if editing && (t.source !== "ssh" || authMode === "stored") && t.credential && !t.credential.startsWith("agent:")}
            <details>
              <summary>Remove stored credential</summary>
              <p>All machines using {t.credential} will lose access.</p>
              <button type="button" onclick={forget}>Delete credential</button>
            </details>
          {/if}
        {:else if step === 3}
          <div class="tools">
            <strong>{t.id}</strong><small class="dim">{chosen.length} of {metrics.length} groups</small>
            <button type="button" onclick={discover}>Rediscover</button>
          </div>
          <div class="tools metric-filters">
            <input
              aria-label="Filter metrics and devices"
              placeholder="Find a metric or device"
              bind:value={filter}
            />
            <Dropdown
              aria-label="Metric preset"
              value={t.preset}
              options={[
                { value: "default", label: "Default preset" },
                { value: "all", label: "All metrics" },
                { value: "custom", label: "Selected only" },
              ]}
              onchange={(value) => {
                t.preset = value;
                t.include = [];
                t.exclude = [];
                t.devices = {};
              }}
            /><button
              type="button"
              onclick={() => {
                t.preset = "custom";
                t.include = [];
                t.exclude = [];
                t.devices = {};
              }}>Clear all</button
            >
          </div>
          {#each metrics as m}
            {@const ids = devices(m)}
            {@const visible = ids?.filter((id) => matches(m) || id.toLowerCase().includes(search))}
            {#if matches(m) || visible?.length}
              <div class="group">
                <div class="tools">
                  <label class="check"
                    ><input
                      type="checkbox"
                      checked={picked(t, m)}
                      disabled={named(m) && !t.devices[m]?.length}
                      onchange={(e) => toggle(t, m, e.currentTarget.checked)}
                    /><b>{names[m] ?? m}</b></label
                  >
                  {#if ids}
                    <small>{ids.filter((id) => selected(m, id)).length} / {ids.length}</small>
                    {#if !named(m)}<button type="button" onclick={() => selectDevices(t, m, undefined)}>All</button>{/if}
                    <button type="button" onclick={() => selectDevices(t, m, [])}>None</button>
                  {:else}<small class="dim">{found[m]} series</small>{/if}
                </div>
                {#if named(m)}<small class="dim">Choose the processes to record. Those with the same name count as one.</small>{/if}
                {#if visible}<div class="devices">
                    {#each visible as id}<label class="check"
                        ><input
                          type="checkbox"
                          checked={selected(m, id)}
                          onchange={(e) => updateDevice(m, id, e.currentTarget.checked)}
                        />{id}</label
                      >{/each}
                  </div>{/if}
              </div>
            {/if}
          {/each}
        {/if}
      </fieldset>
    </div>{/key}
  {#if error}<div role="alert">{error}</div>{/if}
  <footer>
    {#if step > 1}<button
        type="button"
        disabled={busy || saving}
        onclick={() => {
          step--;
          error = message = "";
        }}>Back</button
      >{/if}
    <small role="status">{busy ? "Connecting…" : message}</small>
    <button
      type="button"
      class="primary"
      disabled={busy || saving || (step === 3 && !chosen.length)}
      onclick={() => {
        if (step === 1) next();
        else if (step === 2) void discover();
        else void save();
      }}>{step === 1 ? "Continue" : step === 2 ? "Discover metrics" : "Save machine"}</button
    >
  </footer>
</dialog>

<style>
  .limits {
    border-top: 1px solid var(--line);
    margin-top: 10px;
    padding-top: 10px;
    max-height: 32vh;
    overflow: auto;
  }
  h3 {
    margin: 0;
    font-size: 1em;
  }
  fieldset.limit {
    display: flex;
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 8px 0 0;
    padding: 0;
    border: 0;
  }
  fieldset.limit input {
    flex: 0 1 6.5em;
    width: 6.5em;
    min-width: 0;
  }
  fieldset.limit .number {
    flex-basis: 5em;
    width: 5em;
  }
  .limit button {
    margin-left: auto;
  }
  dialog,
  .group {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 9px;
    color: var(--text);
    padding: 14px;
  }
  .setup {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 14px 0;
  }
  header,
  .machine,
  footer,
  .check,
  .tools {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  header button,
  .machine button,
  footer .primary,
  .tools small {
    margin-left: auto;
  }
  .machine + .machine {
    border-top: 1px solid var(--line);
    margin-top: 10px;
    padding-top: 10px;
  }
  .machine {
    overflow-wrap: anywhere;
  }
  dialog {
    width: min(680px, 90vw);
    max-height: 86vh;
    padding: 22px;
    box-sizing: border-box;
  }
  dialog[open] {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  dialog::backdrop {
    background: #0008;
  }
  h2 {
    font-size: 18px;
    margin: 0;
  }
  ol,
  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
    margin: 0;
    padding: 0;
  }
  ol {
    grid-template-columns: repeat(3, 1fr);
    list-style: none;
  }
  li {
    padding: 10px 0;
    border-bottom: 2px solid var(--line);
    opacity: 0.65;
  }
  li.active {
    border-color: var(--accent, #579df4);
    opacity: 1;
  }
  li b {
    margin-right: 6px;
  }
  .scroll {
    overflow: auto;
    min-height: 0;
    /* Keep borders and focus rings clear of the clipping edge. */
    padding: 4px;
    margin: -4px;
  }
  fieldset {
    min-width: 0;
    min-height: 0;
    border: 0;
    padding: 0;
    margin: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  label:not(.check),
  .source {
    display: grid;
    gap: 7px;
  }
  .check {
    cursor: pointer;
    overflow-wrap: anywhere;
    min-width: 0;
  }
  .source {
    padding: 16px;
    text-align: left;
    line-height: 1.5;
    white-space: normal;
  }
  .source[aria-pressed="true"] {
    border-color: #549df5;
    background: #549df518;
  }
  input:not([type="checkbox"]),
  textarea {
    width: 100%;
    min-width: 0;
    box-sizing: border-box;
    padding: 8px;
    background: var(--bg);
    color: inherit;
    border: 1px solid var(--line);
    border-radius: 5px;
    font: inherit;
  }
  .devices {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    gap: 8px;
    margin-top: 10px;
    max-height: 180px;
    overflow: auto;
  }
  .group {
    padding: 12px;
  }
  .metric-filters {
    flex-wrap: wrap;
  }
  .metric-filters input {
    flex: 1 1 220px;
  }
  .metric-filters :global(.dropdown) {
    width: auto;
    flex: 0 0 auto;
  }
  .tools button {
    white-space: nowrap;
  }
  label :global(.dropdown) {
    width: 100%;
    min-width: 0;
    padding: 8px;
  }
  footer {
    border-top: 1px solid var(--line);
    padding-top: 14px;
  }
  [role="alert"] {
    color: #e76c70;
    overflow-wrap: anywhere;
  }
</style>
