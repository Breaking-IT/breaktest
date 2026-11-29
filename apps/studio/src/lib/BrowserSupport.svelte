<script lang="ts">
  /** The browser-support notice: what is missing, the two install choices, the install's
   * progress, and how it ended. Floating in the main window, or `inline` in the settings,
   * where it also shows what is installed. */
  import { endpointText, headline, installCommand, progress, sizes, sourceLabel, type Choice, type SupportState } from "./browser-support";

  let { state, inline = false, onInstall, onCancel, onDismiss, onContinue, onRunAnyway, onRefresh }: {
    state: SupportState;
    inline?: boolean;
    onInstall: (choice: Choice) => void;
    onCancel: () => void;
    onDismiss?: () => void;
    /** Starts what waited on browser support (a validation or a run). */
    onContinue?: () => void;
    /** Starts what waited without the check: bt says what is missing if it cannot start a browser. */
    onRunAnyway?: () => void;
    onRefresh?: () => void;
  } = $props();

  const size = $derived(sizes(state.status));
  const percent = $derived(progress(state.lines));
  const last = $derived(state.lines.at(-1) ?? "Starting bt browser install…");
  const status = $derived(state.status);
  const where = (installed: boolean | undefined, version: string | null | undefined, path: string | null | undefined, folder: string | null | undefined) =>
    installed ? `${version ?? "installed"}${folder ? ` (${sourceLabel(folder)})` : ""}${path ? ` — ${path}` : ""}` : "not installed";
</script>

{#snippet choices()}
  {#if state.need === "chromium"}
    <div class="choices">
      <button class="primary" onclick={() => onInstall("chromium")}>Install full Chromium<span>about {size.chromium} MB</span></button>
      <p class="dim">Full Chromium opens a window you can follow (Show browser). The headless shell you have runs everything else.</p>
    </div>
  {:else}
    <div class="choices">
      <button class="primary" onclick={() => onInstall("headless")}>Headless only<span>about {size.headless} MB</span></button>
      <p class="dim">Runs browser flows in validations and load tests, without a window.</p>
      <button onclick={() => onInstall("chromium")}>Also full Chromium<span>about {size.headless + size.chromium} MB</span></button>
      <p class="dim">Adds a browser window you can follow while validating (Show browser).</p>
    </div>
  {/if}
{/snippet}

{#snippet commands()}
  <p class="dim small">Command line: <code>{installCommand("headless")}</code> or <code>{installCommand("chromium")}</code>; for all users of this machine <code>sudo bt browser install --system</code> (as administrator on Windows).</p>
{/snippet}

<section class="browser-support" class:inline aria-label="Browser support" role="status" aria-live="polite">
  {#if !inline || state.phase !== "idle"}
    <header>
      <strong>{headline(state) || "Browser support"}</strong>
      {#if onDismiss && !inline && state.phase !== "installing"}<button class="ghost close" aria-label="Close" title="Close" onclick={onDismiss}>×</button>{/if}
    </header>
  {/if}
  {#if inline && status && (state.phase === "idle" || state.phase === "missing" || state.phase === "installed")}
    <dl>
      <dt>Headless shell</dt><dd>{where(status.headless?.installed, status.headless?.browserVersion, status.headless?.path, status.headless?.folder)}</dd>
      <dt>Full Chromium</dt><dd>{where(status.chromium?.installed, status.chromium?.browserVersion, status.chromium?.path, status.chromium?.folder)}</dd>
      <dt>Playwright</dt><dd>{status.package.installed ? `${status.package.version} (${sourceLabel(status.package.source)})` : "not installed"}{status.package.ignored ? ` — ${status.package.ignored}` : ""}</dd>
      <dt>Node</dt><dd>{status.node.error ? status.node.error : `${status.node.version} (${sourceLabel(status.node.source)}) — ${status.node.path}`}</dd>
      <dt>Installs into</dt><dd>{status.root}</dd>
      {#if status.endpoint}<dt>Browser servers</dt><dd class:bad={!!status.endpoint.error}>{endpointText(status)}</dd>{/if}
    </dl>
  {:else if inline && !status}
    <p class="dim">Checking what is installed…</p>
  {/if}
  {#if state.phase === "missing"}
    {#if state.need === "endpoint"}
      <p class="bad">{status?.endpoint?.error}</p>
      <p>Runs use the servers this variable names and nothing installed here. Correct it or remove it where Studio was started, then start Studio again.</p>
    {:else}
      {#if !inline}<p>{state.need === "chromium" ? "" : "Browser flows drive Chromium, which is downloaded once into your user folder."}</p>{/if}
      {#if status?.node.error && !inline}<p class="bad">{status.node.error}</p>{/if}
      {@render choices()}
      {@render commands()}
    {/if}
    {#if onRunAnyway && state.pending && !inline}<div class="row"><button class="ghost" onclick={onRunAnyway} title="Starts without checking: bt says what is missing if it cannot start a browser, and uses BT_BROWSER_ENDPOINT's servers when that is set">{state.pending.validate ? "Validate anyway" : "Run anyway"}</button></div>{/if}
  {:else if state.phase === "installing"}
    <progress max="100" value={percent ?? undefined} aria-label="Download progress"></progress>
    <p class="line" title={last}>{last}</p>
    <div class="row"><button onclick={onCancel}>Cancel</button></div>
  {:else if state.phase === "failed"}
    <p class="bad">{state.error}</p>
    {#if state.lines.length}<details><summary>What bt said</summary><pre>{state.lines.slice(-15).join("\n")}</pre></details>{/if}
    <div class="row"><button class="primary" onclick={() => onInstall(state.choice ?? "headless")}>Try again</button></div>
  {:else if state.phase === "cancelled"}
    <p class="dim">What was downloaded is kept: installing again goes on from there.</p>
    <div class="row"><button class="primary" onclick={() => onInstall(state.choice ?? "headless")}>Install again</button></div>
  {:else if state.phase === "installed"}
    {#if !inline}<p>{state.choice === "chromium" ? "The headless shell and full Chromium are ready." : "The headless shell is ready."}</p>{/if}
    {#if onContinue && state.pending}<div class="row"><button class="primary" onclick={onContinue}>{state.pending.validate ? "Start validation" : "Start the run"}</button></div>{/if}
  {:else if inline && status}
    <div class="row">
      {#if !status.headless?.installed}<button onclick={() => onInstall("headless")}>Install headless shell (about {size.headless} MB)</button>{/if}
      {#if !status.chromium?.installed}<button onclick={() => onInstall("chromium")}>Install full Chromium (about {size.chromium} MB)</button>{/if}
      <button onclick={() => onInstall(status.chromium?.installed ? "chromium" : "headless")} title="Runs bt browser install again: it downloads what is missing or broken and keeps the rest">Repair</button>
      {#if onRefresh}<button class="ghost" onclick={onRefresh}>Check again</button>{/if}
    </div>
    {@render commands()}
  {/if}
</section>

<style>
  .browser-support {
    position: fixed;
    right: 16px;
    bottom: 16px;
    z-index: 9;
    width: min(420px, calc(100vw - 32px));
    padding: 12px 14px;
    background: var(--panel);
    color: var(--text);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.25);
    display: grid;
    gap: 8px;
  }
  .browser-support.inline {
    position: static;
    width: auto;
    box-shadow: none;
    padding: 0;
    border: 0;
    background: none;
  }
  header { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .close { padding: 0 6px; font-size: 16px; line-height: 1; }
  p { margin: 0; }
  .bad { color: var(--bad); }
  .dim { color: var(--dim); }
  .small { font-size: 12px; }
  .choices { display: grid; grid-template-columns: auto 1fr; gap: 6px 10px; align-items: center; }
  .choices button { display: flex; flex-direction: column; align-items: flex-start; text-align: left; }
  .choices button span { font-size: 11px; opacity: 0.8; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  progress { width: 100%; }
  .line { font-family: var(--mono); font-size: 12px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: var(--dim); }
  pre { font-family: var(--mono); font-size: 11px; max-height: 180px; overflow: auto; white-space: pre-wrap; margin: 4px 0 0; }
  code { font-family: var(--mono); }
  dl { display: grid; grid-template-columns: auto 1fr; gap: 2px 10px; margin: 0; font-size: 12px; }
  dt { color: var(--dim); }
  dd { margin: 0; overflow-wrap: anywhere; }
</style>
