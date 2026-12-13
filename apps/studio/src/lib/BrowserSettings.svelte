<script lang="ts">
  // Browser settings as controls: a profile's `browser`, or a flow's `overrides.browser` over the
  // profile's (`mode`). Each control writes only its own key into the form model, which the
  // inspector writes into the source as typed (typescript-forms.ts); a control left alone
  // writes nothing, and clearing one takes the key out and the objects it leaves empty.
  // What each value is, where it comes from and how it is checked: browser-settings.ts.
  import { getContext } from "svelte";
  import { rewriteSettingsKey, type ProjectRewriteSettings } from "./sampler-rewrite";
  import SamplerRewriteSettings from "./SamplerRewriteSettings.svelte";
  import Dropdown from "./Dropdown.svelte";
  import HeaderTable from "./HeaderTable.svelte";
  import BrowserRow from "./BrowserRow.svelte";
  import PatternList from "./PatternList.svelte";
  import { getIn, isObject, type Json, type Key } from "./form-value";
  import {
    COLOR_SCHEMES, DEFAULT_METRICS, INP_REASON, PAGE_METRICS, PATTERN_EXAMPLES, PERMISSIONS, PLAYWRIGHT_VIEWPORT, REDUCED_MOTION, SCREENSHOT_TYPES, SERVICE_WORKERS, HEADLESS_IDENTITIES, NEW_USER_CONTEXTS, NETWORK_NOTE, NETWORK_PRESETS, VIEWPORT_NOTE, VIEWPORT_PRESETS,
    codeSource, countSet, defaultText, durationProblem, editList, editSetting, editSettings, effective, fromForm, isCode, keyName, lookup, metricsChosen, metricsValue, missingMobile, networkChoice, networkDrafts, networkPresetText, networkProblem, networkValue, numberProblem, presetOf, qualityProblem, sizeProblem, toForm, valueText, viewportText,
    type ListEdit, type Path, type Viewport,
  } from "./browser-settings";

  let { data, base, root = base, onEdit, mode, inherited, baseUrl, check, onShowCode, computed }: {
    data: Json;
    /** Where the browser settings are in the form model, and the outermost object an edit may
     *  take out when it is left empty (a flow's `overrides`). */
    base: Key[]; root?: Key[];
    onEdit: (data: Json) => void;
    mode: "profile" | "flow";
    /** A flow's: the browser settings of the profile it runs with. */
    inherited?: unknown;
    /** The HTTP base URL in force: the context's `baseURL` when it sets none. */
    baseUrl?: unknown;
    /** Checks `block` and `ignore` patterns as `bt check` does (Backend.browserPatternCheck). */
    check?: (patterns: string[]) => Promise<(string | null)[]>;
    /** Shows the code of the item, for what is written as code. */
    onShowCode?: () => void;
    /** The source of browser settings the form could not read at all. */
    computed?: string;
  } = $props();

  const rewrites = getContext<ProjectRewriteSettings | undefined>(rewriteSettingsKey);
  const own: any = $derived(getIn(data, base));
  const whole = $derived(computed ?? (isCode(own) ? codeSource(own) : undefined));
  const profile = $derived(mode === "flow" ? inherited : undefined);
  let error = $state("");
  let problems = $state<Record<string, string>>({});

  function act(change: () => Json) {
    try { const next = change(); if (next !== data) onEdit(next); error = ""; }
    catch (e) { error = e instanceof Error ? e.message : String(e); }
  }
  const put = (path: Path, value: unknown) => act(() => editSetting(data, base, path, value, root));
  const mine = (path: Path) => lookup(own, path).value;
  const eff = (path: Path) => effective(profile, own, path);
  function clear(path: Path) { problems[keyName(path)] = ""; put(path, undefined); }
  /** What a control shows when this flow or profile does not set it. */
  function fallback(path: Path): string {
    const from = effective(profile, undefined, path);
    if (from.origin === "profile") return `${valueText(path, from.code ?? from.value)} (profile)`;
    return `${defaultText(path, { baseUrl, timeout: eff(["timeout"]).value })} (default)`;
  }
  /** Text typed into a field: empty clears it, a problem is shown and nothing is written. */
  function typed(path: Path, raw: string, opts: { check?: (text: string) => string; number?: boolean } = {}) {
    const text = raw.trim(), key = keyName(path);
    if (!text) { problems[key] = ""; if (mine(path) !== undefined) put(path, undefined); return; }
    const problem = opts.check?.(text) ?? "";
    problems[key] = problem;
    if (!problem) put(path, opts.number ? Number(text) : toForm(text));
  }
  const shown = (path: Path) => { const v = mine(path); return v === undefined || v === null || typeof v === "object" ? "" : typeof v === "string" ? fromForm(v) : String(v); };
  const rowProps = (path: Path) => ({ path, own, inherited: profile, mode, onClear: () => clear(path), onShowCode, problem: problems[keyName(path)] ?? "" });

  // ---- Resolution
  let custom = $state(false);
  let draftSize = $state<{ width: string; height: string }>({ width: "", height: "" });
  const viewport = $derived(mine(["viewport"]) as Viewport | undefined);
  const preset = $derived(presetOf(viewport));
  const viewportChoice = $derived(viewport === undefined ? (custom ? "custom" : "") : preset && !custom ? preset.id : "custom");
  $effect(() => { const v = viewport ?? (eff(["viewport"]).value as Viewport | undefined) ?? PLAYWRIGHT_VIEWPORT; if (isObject(v)) draftSize = { width: String(v.width), height: String(v.height) }; });
  function chooseViewport(choice: string) {
    if (choice === "") { custom = false; clear(["viewport"]); return; }
    if (choice === "custom") { custom = true; return; }
    const picked = VIEWPORT_PRESETS.find((p) => p.id === choice);
    if (!picked) return;
    custom = false; problems.viewport = "";
    put(["viewport"], { width: picked.width, height: picked.height });
  }
  function typedSize() {
    const problem = sizeProblem(draftSize.width) || sizeProblem(draftSize.height);
    problems.viewport = problem;
    if (!problem) put(["viewport"], { width: Number(draftSize.width), height: Number(draftSize.height) });
  }
  const mobileOffer = $derived(preset?.mobile ? missingMobile(preset, (key) => eff(["context", key]).value ?? (key === "deviceScaleFactor" ? 1 : false)) : {});
  const offerText = $derived(Object.entries(mobileOffer).map(([k, v]) => k === "deviceScaleFactor" ? `${v}× pixel ratio` : k === "isMobile" ? "mobile" : "touch").join(", "));
  const applyMobile = () => act(() => editSettings(data, base, Object.entries(mobileOffer).map(([k, v]) => [["context", k], v] as [Path, unknown]), root));

  // ---- Network
  let customNet = $state(false);
  let draftNet = $state({ latency: "", down: "", up: "" });
  const network = $derived(mine(["network"]));
  const networkCode = $derived(isObject(network) ? Object.values(network).find(isCode) : undefined);
  const networkSelect = $derived(customNet ? "custom" : networkChoice(network));
  const networkHint = $derived.by(() => {
    const shownValue = network ?? (eff(["network"]).value as unknown);
    const preset = NETWORK_PRESETS.find((p) => p.id === shownValue);
    return preset ? networkPresetText(preset) : "";
  });
  $effect(() => { draftNet = networkDrafts(network); });
  function chooseNetwork(choice: string) {
    if (choice === "") { customNet = false; clear(["network"]); return; }
    if (choice === "custom") { customNet = true; if (typeof network === "string") draftNet = networkDrafts(network); return; }
    customNet = false; problems.network = "";
    put(["network"], choice);
  }
  function typedNetwork() {
    const problem = networkProblem(draftNet);
    problems.network = problem;
    if (problem) return;
    const value = networkValue(draftNet);
    if (value === undefined) { if (mine(["network"]) !== undefined) put(["network"], undefined); }
    else put(["network"], value);
  }

  // ---- Recording
  const metricsSet = $derived(eff(["metrics"]));
  const chosen = $derived(metricsChosen(metricsSet.value));
  function toggleMetric(name: string, on: boolean) {
    const value = metricsValue(on ? [...chosen, name] : chosen.filter((m) => m !== name));
    // A profile's default set is no setting at all; a flow's says so, over the profile's list.
    put(["metrics"], value === true && mode === "profile" ? undefined : value);
  }
  const shotType = $derived(eff(["screenshots", "type"]).value ?? "webp");

  // ---- Device and locale
  const DEVICE: Path[] = [["context", "isMobile"], ["context", "hasTouch"], ["context", "deviceScaleFactor"], ["context", "userAgent"], ["headlessIdentity"], ["context", "locale"], ["context", "timezoneId"], ["context", "colorScheme"], ["context", "reducedMotion"], ["context", "geolocation"], ["context", "permissions"], ["context", "offline"], ["context", "javaScriptEnabled"]];
  const REQUESTS: Path[] = [["block"], ["ignore"]];
  const SECURITY: Path[] = [["context", "ignoreHTTPSErrors"], ["context", "httpCredentials"], ["context", "extraHTTPHeaders"], ["context", "bypassCSP"], ["context", "serviceWorkers"], ["context", "baseURL"]];
  const LOCALES = ["en-US", "en-GB", "nl-NL", "de-DE", "fr-FR", "es-ES", "it-IT", "pt-BR", "pl-PL", "sv-SE", "ja-JP", "zh-CN"];
  const zones: string[] = (() => { try { return (Intl as unknown as { supportedValuesOf(k: string): string[] }).supportedValuesOf("timeZone"); } catch { return ["UTC", "Europe/Amsterdam", "Europe/London", "America/New_York", "Asia/Tokyo"]; } })();
  const listId = $props.id();
  let geo = $state({ latitude: "", longitude: "", accuracy: "" });
  $effect(() => { const g = mine(["context", "geolocation"]) as any; geo = isObject(g) ? { latitude: String(g.latitude ?? ""), longitude: String(g.longitude ?? ""), accuracy: g.accuracy === undefined ? "" : String(g.accuracy) } : { latitude: "", longitude: "", accuracy: "" }; });
  function typedGeo() {
    const path = ["context", "geolocation"];
    if (!geo.latitude.trim() && !geo.longitude.trim() && !geo.accuracy.trim()) { clear(path); return; }
    const problem = (numberProblem(geo.latitude, { min: -90, max: 90 }) && `Latitude: ${numberProblem(geo.latitude, { min: -90, max: 90 })}`)
      || (numberProblem(geo.longitude, { min: -180, max: 180 }) && `Longitude: ${numberProblem(geo.longitude, { min: -180, max: 180 })}`)
      || (geo.accuracy.trim() && numberProblem(geo.accuracy, { min: 0 }) ? `Accuracy: ${numberProblem(geo.accuracy, { min: 0 })} (meters)` : "");
    problems[keyName(path)] = problem;
    if (!problem) put(path, { latitude: Number(geo.latitude), longitude: Number(geo.longitude), ...(geo.accuracy.trim() ? { accuracy: Number(geo.accuracy) } : {}) });
  }
  const permissions = $derived((eff(["context", "permissions"]).value ?? []) as Json[]);
  const permissionChoices = $derived([...PERMISSIONS, ...permissions.filter((p): p is string => typeof p === "string" && !PERMISSIONS.includes(p))]);
  function togglePermission(name: string, on: boolean) {
    const list = permissions.filter((p) => p !== name);
    const next = on ? [...list, name] : list;
    put(["context", "permissions"], next.length ? next : undefined);
  }

  // ---- Requests
  const list = (key: string) => { const v = mine([key]); return Array.isArray(v) ? v : []; };
  const texts = (key: string) => list(key).filter((v): v is string => typeof v === "string" && !isCode(v)).map(fromForm);
  const editPatterns = (key: string, edit: ListEdit) => act(() => editList(data, base, [key], edit, root, mode === "flow"));
  const profileList = (path: Path) => effective(profile, undefined, path);

  // ---- Security and network
  let credentials = $state({ username: "", password: "" });
  $effect(() => { const c = mine(["context", "httpCredentials"]) as any; credentials = isObject(c) ? { username: typeof c.username === "string" && !isCode(c.username) ? fromForm(c.username) : "", password: typeof c.password === "string" && !isCode(c.password) ? fromForm(c.password) : "" } : { username: "", password: "" }; });
  const credentialCode = $derived.by(() => { const c = mine(["context", "httpCredentials"]) as any; return isObject(c) ? [c.username, c.password].find(isCode) : undefined; });
  function typedCredentials() {
    const path = ["context", "httpCredentials"];
    if (!credentials.username && !credentials.password) { clear(path); return; }
    put(path, { username: toForm(credentials.username), password: toForm(credentials.password) });
  }
  const headersPath = $derived([...base, "context", "extraHTTPHeaders"]);
  function editHeaders(next: Json) {
    const map = getIn(next, headersPath);
    act(() => isObject(map) && !Object.keys(map).length ? editSetting(next, base, ["context", "extraHTTPHeaders"], undefined, root) : next);
  }
  const startFrom = (path: Path) => { const from = profileList(path); if (from.value !== undefined && from.code === undefined) put(path, structuredClone(from.value)); };

  const opened = (paths: Path[]) => countSet(own, paths) > 0;
  const count = (paths: Path[]) => { const n = countSet(own, paths); return n ? ` · ${n} set${mode === "flow" ? " for this flow" : ""}` : ""; };
  const label = (value: string) => value === "no-preference" ? "No preference" : value.charAt(0).toUpperCase() + value.slice(1);
</script>

{#snippet tri(path: Path, name: string, on = "On", off = "Off")}
  <Dropdown aria-label={name} unset={mine(path) === undefined} value={mine(path) === undefined ? "" : String(mine(path))}
    onchange={(v) => v === "" ? clear(path) : put(path, v === "true")}
    options={[{ value: "", label: fallback(path) }, { value: "true", label: on }, { value: "false", label: off }]} />
{/snippet}
{#snippet choice(path: Path, name: string, values: readonly string[])}
  <Dropdown aria-label={name} unset={mine(path) === undefined} value={mine(path) === undefined ? "" : String(mine(path))}
    onchange={(v) => v === "" ? clear(path) : put(path, v)}
    options={[{ value: "", label: fallback(path) }, ...values.map((v) => ({ value: v, label: label(v) }))]} />
{/snippet}
{#snippet field(path: Path, name: string, opts: { check?: (text: string) => string; number?: boolean; list?: string; type?: string } = {})}
  <input aria-label={name} type={opts.type ?? "text"} class:mono={!opts.number} list={opts.list} value={shown(path)} placeholder={fallback(path)}
    onchange={(e) => typed(path, e.currentTarget.value, opts)} />
{/snippet}

<div class="browser-settings">
  {#if whole !== undefined}
    <div class="whole" role="note">
      <p>These browser settings are written as code, so they are edited in the code view:</p>
      <code>{whole}</code>
      {#if onShowCode}<button onclick={onShowCode}>Show code</button>{/if}
    </div>
  {:else}
    <p class="hint">{mode === "flow" ? "What is set here applies to this flow with any profile; the rest comes from the profile it runs with." : "How the page of every browser flow looks and behaves with this profile. A flow can override each setting."}</p>
    {#if error}<p class="error" role="alert">{error}</p>{/if}

    <h4>Resolution</h4>
    <BrowserRow label="Viewport" {...rowProps(["viewport"])} hint={VIEWPORT_NOTE}>
      <Dropdown aria-label="Viewport" unset={viewport === undefined && !custom} value={viewportChoice} onchange={chooseViewport}
        options={[{ value: "", label: fallback(["viewport"]) }, ...VIEWPORT_PRESETS.map((p) => ({ value: p.id, label: p.label })), { value: "custom", label: viewport && !preset ? `Custom: ${viewportText(viewport)}` : "Custom size…" }]} />
      {#if viewportChoice === "custom"}
        <div class="size">
          <input aria-label="Viewport width in pixels" inputmode="numeric" bind:value={draftSize.width} onchange={typedSize} onkeydown={(e) => { if (e.key === "Enter") typedSize(); }} />
          <span aria-hidden="true">×</span>
          <input aria-label="Viewport height in pixels" inputmode="numeric" bind:value={draftSize.height} onchange={typedSize} onkeydown={(e) => { if (e.key === "Enter") typedSize(); }} />
          <span class="dim">pixels</span>
        </div>
      {/if}
      {#if offerText}
        <p class="offer">A {preset?.kind} size. Sites often need a {preset?.kind}'s settings too: <button class="ghost link" onclick={applyMobile}>Also set {offerText}</button></p>
      {/if}
    </BrowserRow>

    <h4>Timeouts</h4>
    <BrowserRow label="Action timeout" {...rowProps(["timeout"])} hint="How long a click, fill or similar call may take.">
      {@render field(["timeout"], "Action timeout", { check: durationProblem })}
    </BrowserRow>
    <BrowserRow label="Navigation timeout" {...rowProps(["navigationTimeout"])} hint="How long goto, reload and similar calls may take.">
      {@render field(["navigationTimeout"], "Navigation timeout", { check: durationProblem })}
    </BrowserRow>

    <h4>New users</h4>
    <BrowserRow label="New user's context" {...rowProps(["newUserContext"])} hint="new: every new user gets a new context, as a browser that starts fresh, with its own connections to the site. reset: a new user takes over the context and page of a user that ended before it, with its cookies, cache and storage cleared, at about 11% less browser CPU; its connections to the site stay open, so the site sees far fewer new connections and TLS handshakes than its new users would make. A context the flow routed or gave headers, init scripts or permissions is never handed on.">
      {@render choice(["newUserContext"], "New user's context", NEW_USER_CONTEXTS)}
    </BrowserRow>

    <h4>Network</h4>
    <BrowserRow label="Network" {...rowProps(["network"])} hint={NETWORK_NOTE}>
      <Dropdown aria-label="Network" unset={network === undefined && !customNet} value={networkSelect} onchange={chooseNetwork}
        options={[{ value: "", label: mode === "flow" ? fallback(["network"]) : "No throttling" }, ...(mode === "flow" || network === "none" ? [{ value: "none", label: "None (turns the profile's off)" }] : []), ...NETWORK_PRESETS.map((p) => ({ value: p.id, label: p.label })), { value: "custom", label: "Custom…" }]} />
      {#if networkHint && networkSelect !== "custom"}<p class="hint">{networkHint}</p>{/if}
      {#if networkSelect === "custom"}
        {#if networkCode}
          <div class="whole small" role="note"><span class="dim">Set in code:</span> <code>{codeSource(networkCode)}</code>{#if onShowCode}<button class="ghost link" onclick={onShowCode}>Show code</button>{/if}</div>
        {:else}
          <div class="net">
            {#each [["latency", "Latency", "ms", "none"], ["down", "Download", "kbit/s", "unlimited"], ["up", "Upload", "kbit/s", "unlimited"]] as [key, name, unit, empty] (key)}
              <label>
                <span class="net-name">{name} <span class="dim">({unit})</span></span>
                <input inputmode="decimal" placeholder={empty} bind:value={draftNet[key as "latency" | "down" | "up"]} onchange={typedNetwork} onkeydown={(e) => { if (e.key === "Enter") typedNetwork(); }} />
              </label>
            {/each}
          </div>
          <p class="hint">Leave a field empty for no added latency or no limit.</p>
        {/if}
      {/if}
    </BrowserRow>

    <h4>Recording</h4>
    <BrowserRow label="Record requests" {...rowProps(["capture"])} hint="Every request the page sends is a request sample. Turning this off also disables page metrics.">
      {@render tri(["capture"], "Record requests")}
    </BrowserRow>
    <BrowserRow label="Record Playwright action timings" {...rowProps(["actionTimings"])} hint="Time browser actions, waits and web assertions as custom samples. Defaults to on in validation and off in load tests.">
      {@render tri(["actionTimings"], "Record Playwright action timings")}
    </BrowserRow>
    <BrowserRow label="Page metrics" {...rowProps(["metrics"])} replaced>
      <div class="checks" role="group" aria-label="Page metrics">
        {#each PAGE_METRICS as name}
          <label title={name === "INP" ? INP_REASON : ""}><input type="checkbox" checked={chosen.includes(name)} onchange={(e) => toggleMetric(name, e.currentTarget.checked)} /> {name}{#if DEFAULT_METRICS.includes(name)}<span class="dim"> (default)</span>{/if}</label>
        {/each}
      </div>
      <p class="hint">INP: {INP_REASON}</p>
    </BrowserRow>
    <BrowserRow label="Screenshot on error" {...rowProps(["screenshots", "onError"])} hint="Of a failed transaction, kept with its error when the run stores error details.">
      {@render tri(["screenshots", "onError"], "Screenshot on error")}
    </BrowserRow>
    <BrowserRow label="Screenshot type" {...rowProps(["screenshots", "type"])}>
      {@render choice(["screenshots", "type"], "Screenshot type", SCREENSHOT_TYPES)}
    </BrowserRow>
    {#if shotType === "jpeg" || shotType === "webp" || mine(["screenshots", "quality"]) !== undefined}
      <BrowserRow label="Screenshot quality" {...rowProps(["screenshots", "quality"])} hint="1 to 100; WebP at 100 is lossless.">
        {@render field(["screenshots", "quality"], "Screenshot quality", { number: true, check: (t) => qualityProblem(t, shotType) })}
      </BrowserRow>
    {/if}

    <details open={opened(DEVICE)}>
      <summary>Device and locale<span class="dim">{count(DEVICE)}</span></summary>
      <BrowserRow label="Mobile" {...rowProps(["context", "isMobile"])} hint="The page's meta viewport tag is honoured.">{@render tri(["context", "isMobile"], "Mobile")}</BrowserRow>
      <BrowserRow label="Touch" {...rowProps(["context", "hasTouch"])}>{@render tri(["context", "hasTouch"], "Touch")}</BrowserRow>
      <BrowserRow label="Pixel ratio" {...rowProps(["context", "deviceScaleFactor"])} hint="Device scale factor: 2 or 3 for most phones. Higher costs more to draw.">
        {@render field(["context", "deviceScaleFactor"], "Pixel ratio", { number: true, check: (t) => numberProblem(t, { min: 0, above: true }) })}
      </BrowserRow>
      <BrowserRow label="User agent" {...rowProps(["context", "userAgent"])}>{@render field(["context", "userAgent"], "User agent")}</BrowserRow>
      <BrowserRow label="Headless identity" {...rowProps(["headlessIdentity"])} hint="chrome: a headless browser reports the regular Chrome it is, as when headed, without the headless marker in its user agent and client hints. headless: its own HeadlessChrome identity. A user agent set above replaces either.">{@render choice(["headlessIdentity"], "Headless identity", HEADLESS_IDENTITIES)}</BrowserRow>
      <BrowserRow label="Locale" {...rowProps(["context", "locale"])} hint="Sets navigator.language and the Accept-Language header, for example nl-NL.">{@render field(["context", "locale"], "Locale", { list: `${listId}-locales` })}</BrowserRow>
      <BrowserRow label="Time zone" {...rowProps(["context", "timezoneId"])}>{@render field(["context", "timezoneId"], "Time zone", { list: `${listId}-zones` })}</BrowserRow>
      <BrowserRow label="Colour scheme" {...rowProps(["context", "colorScheme"])}>{@render choice(["context", "colorScheme"], "Colour scheme", COLOR_SCHEMES)}</BrowserRow>
      <BrowserRow label="Reduced motion" {...rowProps(["context", "reducedMotion"])}>{@render choice(["context", "reducedMotion"], "Reduced motion", REDUCED_MOTION)}</BrowserRow>
      <BrowserRow label="Location" {...rowProps(["context", "geolocation"])} hint="Read by the page only with the geolocation permission.">
        <div class="geo">
          <input aria-label="Latitude" placeholder="latitude" bind:value={geo.latitude} onchange={typedGeo} />
          <input aria-label="Longitude" placeholder="longitude" bind:value={geo.longitude} onchange={typedGeo} />
          <input aria-label="Accuracy in meters" placeholder="accuracy (m)" bind:value={geo.accuracy} onchange={typedGeo} />
        </div>
      </BrowserRow>
      <BrowserRow label="Permissions" {...rowProps(["context", "permissions"])} replaced>
        <div class="checks" role="group" aria-label="Permissions">
          {#each permissionChoices as name}
            <label><input type="checkbox" checked={permissions.includes(name)} onchange={(e) => togglePermission(name, e.currentTarget.checked)} /> {name}</label>
          {/each}
        </div>
      </BrowserRow>
      <BrowserRow label="Offline" {...rowProps(["context", "offline"])}>{@render tri(["context", "offline"], "Offline")}</BrowserRow>
      <BrowserRow label="JavaScript" {...rowProps(["context", "javaScriptEnabled"])}>{@render tri(["context", "javaScriptEnabled"], "JavaScript")}</BrowserRow>
      <datalist id={`${listId}-locales`}>{#each LOCALES as l}<option value={l}></option>{/each}</datalist>
      <datalist id={`${listId}-zones`}>{#each zones as z}<option value={z}></option>{/each}</datalist>
    </details>

    <details open={opened(REQUESTS)}>
      <summary>Requests<span class="dim">{count(REQUESTS)}</span></summary>
      <p class="hint">{PATTERN_EXAMPLES}</p>
      {#each [["block", "Block", "Requests the browser does not send. A blocked page fails its load."], ["ignore", "Ignore", "Requests sent as usual but not recorded and never failing a transaction."]] as [key, name, help]}
        <BrowserRow label={name} {...rowProps([key])} hint={help} replaced>
          <PatternList label={name} items={list(key)} other={key === "ignore" ? texts("block") : []} otherLabel={key === "ignore" ? "Block" : ""} onEdit={(edit) => editPatterns(key, edit)} {check} {onShowCode} />
          {#if mode === "flow" && mine([key]) === undefined && profileList([key]).origin === "profile" && profileList([key]).code === undefined}
            <button class="ghost link" onclick={() => startFrom([key])}>Start from the profile's list</button>
          {/if}
          {#if mode === "flow" && Array.isArray(mine([key])) && !list(key).length}<p class="hint">Empty: this flow {key === "block" ? "blocks" : "ignores"} nothing.</p>{/if}
        </BrowserRow>
      {/each}
      {#if rewrites && rewrites.text !== undefined}
        <SamplerRewriteSettings text={rewrites.text} samples={rewrites.samples} onEdit={rewrites.edit} />
      {/if}
    </details>

    <details open={opened(SECURITY)}>
      <summary>Security and network<span class="dim">{count(SECURITY)}</span></summary>
      <BrowserRow label="Ignore certificate errors" {...rowProps(["context", "ignoreHTTPSErrors"])}>{@render tri(["context", "ignoreHTTPSErrors"], "Ignore certificate errors")}</BrowserRow>
      <BrowserRow label="HTTP credentials" {...rowProps(["context", "httpCredentials"])}
        hint={'Typed here, the password is saved as plain text in the config. To keep it out of the file, write password: env("BROWSER_PASSWORD") in the code and run with --param BROWSER_PASSWORD=…. secret() does not work here: browser settings are not templated.'}>
        {#if credentialCode}
          <div class="whole small" role="note"><span class="dim">Set in code:</span> <code>{codeSource(credentialCode)}</code>{#if onShowCode}<button class="ghost link" onclick={onShowCode}>Show code</button>{/if}</div>
        {:else}
          <div class="geo">
            <input aria-label="HTTP user name" placeholder="user name" autocomplete="off" bind:value={credentials.username} onchange={typedCredentials} />
            <input aria-label="HTTP password" placeholder="password" type="password" autocomplete="off" bind:value={credentials.password} onchange={typedCredentials} />
          </div>
        {/if}
      </BrowserRow>
      <BrowserRow label="Extra headers" {...rowProps(["context", "extraHTTPHeaders"])} replaced hint="Sent by the page with every request.">
        <HeaderTable {data} path={headersPath} title="Extra headers" onEdit={editHeaders} />
        {#if mode === "flow" && mine(["context", "extraHTTPHeaders"]) === undefined && profileList(["context", "extraHTTPHeaders"]).origin === "profile" && profileList(["context", "extraHTTPHeaders"]).code === undefined}
          <button class="ghost link" onclick={() => startFrom(["context", "extraHTTPHeaders"])}>Start from the profile's headers</button>
        {/if}
      </BrowserRow>
      <BrowserRow label="Bypass CSP" {...rowProps(["context", "bypassCSP"])} hint="Ignore the pages' Content-Security-Policy.">{@render tri(["context", "bypassCSP"], "Bypass CSP")}</BrowserRow>
      <BrowserRow label="Service workers" {...rowProps(["context", "serviceWorkers"])}>{@render choice(["context", "serviceWorkers"], "Service workers", SERVICE_WORKERS)}</BrowserRow>
      <BrowserRow label="Base URL" {...rowProps(["context", "baseURL"])} hint="What page.goto(&quot;/path&quot;) and similar calls are relative to.">{@render field(["context", "baseURL"], "Base URL")}</BrowserRow>
    </details>
  {/if}
</div>

<style>
  .browser-settings { container-type: inline-size; min-width: 0; }
  h4 { margin: 14px 0 4px; font-size: 12px; font-weight: 600; }
  .hint { color: var(--dim); font-size: 11px; margin: 0 0 8px; line-height: 1.5; max-width: 640px; }
  .error { color: var(--bad); font-size: 12px; }
  .dim { color: var(--dim); font-weight: 400; }
  details { border: 1px solid var(--line); border-radius: 6px; padding: 6px 10px; margin: 12px 0; }
  summary { cursor: pointer; font-size: 12px; font-weight: 600; }
  .size, .geo { display: flex; gap: 6px; align-items: center; margin-top: 6px; min-width: 0; }
  .size input { width: 80px !important; }
  .geo input { flex: 1; min-width: 0; }
  .net { display: flex; gap: 6px; margin-top: 6px; min-width: 0; }
  .net label { flex: 1; min-width: 0; display: flex; flex-direction: column; justify-content: flex-end; gap: 3px; }
  .net-name { font-size: 11px; }
  .net input { width: 100%; min-width: 0; }
  .checks { display: flex; flex-wrap: wrap; gap: 4px 14px; padding-top: 5px; }
  .checks label { display: inline-flex; gap: 5px; align-items: center; white-space: nowrap; }
  .checks input { accent-color: var(--accent); margin: 0; }
  .offer { font-size: 11px; margin: 6px 0 0; color: var(--text); }
  .link { color: var(--accent); padding: 0 4px; font-size: 11px; }
  .whole { border: 1px dashed var(--line); border-radius: 6px; padding: 10px 12px; margin: 12px 0; font-size: 12px; }
  .whole.small { padding: 5px 8px; margin: 0; }
  .whole code { display: block; font-family: var(--mono); font-size: 11px; white-space: pre-wrap; overflow-wrap: anywhere; margin: 6px 0; }
  .whole.small code { display: inline; }
  .whole p { margin: 0; }
</style>
