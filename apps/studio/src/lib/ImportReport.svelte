<script lang="ts">
  // The report of a JMX or NeoLoad import: a few counts that pick the list below them, one list
  // at a time, its entries grouped by what they say and the groups collapsed while there are
  // several. The work (markers to translate or fix) comes first.
  import { importKind, needsImportChat } from "./import-chat";
  import Dropdown from "./Dropdown.svelte";
  import { reportTabs, type ReportEntry, type ReportGroup, type ReportTabId } from "./jmx-report";
  import { scriptOfNote } from "./script-translate";
  import type { ImportNote, JmxImported } from "./backend";

  type Translation = { status: "running" | "done" | "failed"; message: string; notes?: string };
  let {
    imported,
    translations,
    translator = $bindable(""),
    chatAgents,
    agents,
    agentName,
    translatable,
    canGo,
    onGo,
    onTranslate,
    onTranslateAll,
    onFinishImport,
    drafting,
    draftError,
    onClose,
  }: {
    imported: JmxImported & { source: string };
    translations: Record<number, Translation>;
    translator?: string;
    /** Agent CLIs that chat; `agents` those that translate a single marker. */
    chatAgents: string[];
    agents: string[];
    agentName: (agent: string) => string;
    /** Indexes of the markers an agent can still translate. */
    translatable: number[];
    canGo: (note: ImportNote) => boolean;
    onGo: (note: ImportNote) => void;
    onTranslate: (indexes: number[]) => void;
    onTranslateAll: () => void;
    onFinishImport: () => void;
    drafting: boolean;
    draftError: string;
    onClose: () => void;
  } = $props();

  const name = $derived(imported.source.split(/[\\/]/).pop() ?? imported.source);
  const kind = $derived(importKind(imported) === "JMeter" ? "JMeter test plan" : `${importKind(imported)} project`);
  const tabs = $derived(reportTabs(imported.report, (reason) => !!scriptOfNote(reason)));
  const shown = $derived(tabs.filter((tab) => tab.count || tab.groups.length));
  let picked = $state<ReportTabId | null>(null);
  const tab = $derived(shown.find((t) => t.id === picked) ?? shown[0]);
  const running = $derived(Object.values(translations).some((t) => t.status === "running"));
  const stats = $derived([
    [imported.report.flows, "flow", "flows"],
    [imported.report.requests, "request", "requests"],
    [imported.report.scripts.length, "script", "scripts"],
  ].filter(([n]) => (n as number) > 0) as [number, string, string][]);
  // Groups open when they are few; a long group shows its first entries until asked for all.
  let open = $state<Record<string, boolean>>({});
  let all = $state<Record<string, boolean>>({});
  const LIMIT = 60;
  const isOpen = (group: ReportGroup, groups: ReportGroup[]) => open[`${tab?.id}:${group.key}`] ?? (groups.length === 1 || groups.reduce((n, g) => n + g.entries.length, 0) <= 12);
  const visible = (group: ReportGroup) => (all[`${tab?.id}:${group.key}`] ? group.entries : group.entries.slice(0, LIMIT));
  const tone: Record<ReportTabId, string> = { todo: "warn", review: "accent", unsupported: "bad", leftOut: "", scripts: "", correlations: "" };

  function keys(event: KeyboardEvent) {
    if (!(event.target as Element).closest('[role="tablist"]') || !["ArrowLeft", "ArrowRight"].includes(event.key) || !tab) return;
    event.preventDefault();
    const at = shown.indexOf(tab);
    picked = shown[(at + (event.key === "ArrowRight" ? 1 : shown.length - 1)) % shown.length].id;
    requestAnimationFrame(() => document.getElementById(`import-tab-${picked}`)?.focus());
  }
</script>

<div class="backdrop">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="report" role="dialog" tabindex="-1" aria-labelledby="import-report-title" onclick={(event) => event.stopPropagation()} onkeydown={keys}>
    <header>
      <h3 id="import-report-title">Imported {name}</h3>
      <p class="dim">The {kind} is converted to <code>{imported.path}</code>; the original is not changed.</p>
      {#if imported.results}<p class="results">{imported.results}</p>{/if}
      {#if stats.length}
        <p class="stats">{#each stats as [n, one, many], i (one)}{#if i}<span class="dot">·</span>{/if}<strong>{n.toLocaleString()}</strong> {n === 1 ? one : many}{/each}</p>
      {/if}
    </header>

    {#if !shown.length}
      <p class="clean">No flow conversion issues to review.</p>
    {:else}
      <div class="tabs" role="tablist" aria-label="Import report">
        {#each shown as t (t.id)}
          <button id={`import-tab-${t.id}`} role="tab" class={`tile ${tone[t.id]}`} class:zero={!t.count} aria-selected={t === tab} tabindex={t === tab ? 0 : -1} aria-controls="import-panel" onclick={() => (picked = t.id)}>
            <strong>{t.count.toLocaleString()}</strong><span>{t.label}</span>
          </button>
        {/each}
      </div>

      {#if tab}
        <div class="panel" id="import-panel" role="tabpanel" aria-labelledby={`import-tab-${tab.id}`}>
          <p class="hint">{tab.hint}</p>
          {#if tab.id === "todo" && chatAgents.length && translatable.length}
            <div class="translate">
              {#if chatAgents.length > 1}
                <Dropdown aria-label="Agent to translate with" bind:value={translator} disabled={running} options={chatAgents.map((agent) => ({ value: agent, label: agentName(agent) }))} />
              {/if}
              <button onclick={onTranslateAll} disabled={!translator || running}>Translate {translatable.length} script{translatable.length === 1 ? "" : "s"} in chat</button>
            </div>
          {/if}

          {#if tab.id === "scripts"}
            <ul class="rows">
              {#each imported.report.scripts as script (script.file)}
                <li><span class="title"><code>{script.file.replace(/^scripts\//, "")}</code></span><span class="where">{script.language}, {script.lines} line{script.lines === 1 ? "" : "s"}{script.uses > 1 ? `, used ${script.uses}×` : ""}</span></li>
              {/each}
            </ul>
          {:else if tab.id === "correlations"}
            <ul class="rows">
              {#each imported.report.correlations ?? [] as line (line)}<li><span class="title">{line}</span></li>{/each}
            </ul>
          {:else}
            {#each tab.groups as group (group.key)}
              {@const id = `${tab.id}:${group.key}`}
              {@const expanded = isOpen(group, tab.groups)}
              <section class="group">
                <button class="group-head" aria-expanded={expanded} onclick={() => (open[id] = !expanded)}>
                  <span class="caret">{expanded ? "▾" : "▸"}</span>
                  <span class="label">{group.label}</span>
                  {#if group.reason}<span class="reason">{group.reason}</span>{/if}
                  <span class="count">{group.entries.length}</span>
                </button>
                {#if expanded}
                  <ul class="rows">
                    {#each visible(group) as entry, i (i)}
                      {@render row(entry)}
                    {/each}
                  </ul>
                  {#if group.entries.length > LIMIT && !all[id]}
                    <button class="link more" onclick={() => (all[id] = true)}>Show all {group.entries.length}</button>
                  {/if}
                {/if}
              </section>
            {/each}
          {/if}
        </div>
      {/if}
    {/if}

    {#if draftError}<p role="alert">{draftError}</p>{/if}
    <footer>
      {#if tab?.id === "todo" || tab?.id === "review"}<span class="dim">Search the project for <code>(bt import)</code> to find each marker.</span>{/if}
      {#if needsImportChat(imported.report)}
        <button class="finish" onclick={onFinishImport} disabled={!chatAgents.length || running || drafting}
          title={chatAgents.length ? "Review the generated prompt in Chat before sending" : "Connect a coding agent to use Chat"}>Ask Chat to finish import</button>
      {/if}
      <button class="primary" onclick={onClose}>Done</button>
    </footer>
  </div>
</div>

{#snippet row(entry: ReportEntry)}
  {@const t = entry.manual !== undefined ? translations[entry.manual] : undefined}
  <li class:done={entry.done}>
    <span class="title">
      {#if entry.note && canGo(entry.note)}<button class="link" onclick={() => onGo(entry.note!)} title="Go to this step">{entry.title}</button>{:else}{entry.title}{/if}
      {#if entry.done}<span class="badge">translated</span>{/if}
    </span>
    {#if entry.where && entry.where !== entry.title}<span class="where">{entry.where}</span>{/if}
    {#if entry.manual !== undefined && !entry.done && agents.includes(translator) && scriptOfNote(imported.report.manual[entry.manual].reason) && t?.status !== "running"}
      <button class="link act" onclick={() => onTranslate([entry.manual!])} disabled={!translator}>{t?.status === "failed" ? "Try again" : "Translate"} with {agentName(translator)}</button>
    {/if}
    {#if t}
      <div class="translation" class:bad={t.status === "failed"} role={t.status === "failed" ? "alert" : "status"}>
        {#if t.status === "failed"}<pre>{t.message}</pre>{:else}<span class:dim={t.status === "running"}>{t.message}</span>{#if t.notes}<span class="dim"> {t.notes}</span>{/if}{/if}
      </div>
    {/if}
  </li>
{/snippet}

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
  .report {
    display: flex; flex-direction: column;
    width: min(760px, calc(100vw - 48px)); min-height: min(380px, calc(100vh - 80px)); max-height: min(680px, calc(100vh - 80px));
    background: var(--panel); border: 1px solid var(--line); border-radius: 10px;
    user-select: text; overflow: hidden;
  }
  .results { max-height: 7em; overflow: auto; overflow-wrap: anywhere; }
  header { padding: 16px 20px 0; }
  h3 { margin: 0 0 4px; font-size: 15px; overflow-wrap: anywhere; }
  header p { margin: 0 0 6px; font-size: 12px; }
  code { overflow-wrap: anywhere; font-size: 11.5px; }
  .stats { color: var(--text); font-size: 12.5px; }
  .stats .dot { color: var(--dim); margin: 0 6px; }
  .clean { padding: 24px 20px; margin: 0; }

  .tabs { display: flex; flex-wrap: wrap; gap: 8px; padding: 10px 20px 12px; border-bottom: 1px solid var(--line); }
  .tile {
    display: flex; flex-direction: column; align-items: flex-start; gap: 2px;
    min-width: 96px; padding: 8px 12px; border-radius: 8px;
    background: var(--raised); border: 1px solid var(--line); color: var(--dim); cursor: pointer; text-align: left;
  }
  .tile strong { font-size: 18px; line-height: 1.1; color: var(--text); font-variant-numeric: tabular-nums; }
  .tile span { font-size: 11.5px; }
  .tile.warn strong { color: var(--warn); }
  .tile.accent strong { color: var(--accent); }
  .tile.bad strong { color: var(--bad); }
  .tile.zero strong { color: var(--dim); }
  .tile[aria-selected="true"] { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); color: var(--text); }
  .tile:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }

  .panel { flex: 1; min-height: 0; overflow-y: auto; padding: 12px 20px; }
  .hint { margin: 0 0 10px; font-size: 12px; color: var(--dim); }
  .translate { display: flex; gap: 8px; align-items: center; margin: 0 0 12px; }

  .group { border: 1px solid var(--line); border-radius: 8px; margin: 0 0 6px; }
  .group-head {
    display: flex; align-items: baseline; gap: 8px; width: 100%;
    padding: 7px 10px; background: var(--raised); border: none; border-radius: 7px; color: var(--text); cursor: pointer; text-align: left; font: inherit; font-size: 12.5px;
    position: sticky; top: -12px; z-index: 1;
  }
  .group-head[aria-expanded="true"] { border-radius: 7px 7px 0 0; }
  .group-head .caret { width: 10px; color: var(--dim); flex: none; }
  .group-head .label { font-weight: 600; flex: none; }
  .group-head .reason { color: var(--dim); flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .group-head .count { margin-left: auto; color: var(--dim); font-variant-numeric: tabular-nums; flex: none; }

  .rows { list-style: none; margin: 0; padding: 4px 10px 6px 28px; font-size: 12px; }
  .panel > .rows { padding-left: 0; }
  .rows li { padding: 4px 0; border-top: 1px solid color-mix(in srgb, var(--line) 60%, transparent); }
  .rows li:first-child { border-top: none; }
  .rows li.done .title { color: var(--dim); }
  .title { display: block; overflow-wrap: anywhere; }
  .where { display: block; color: var(--dim); font-size: 11px; overflow-wrap: anywhere; }
  .badge { margin-left: 6px; padding: 0 6px; border-radius: 8px; background: color-mix(in srgb, var(--ok) 18%, transparent); color: var(--ok); font-size: 10.5px; }
  .act { font-size: 11.5px; margin-top: 2px; }
  .more { margin: 0 0 8px 28px; font-size: 12px; }
  .translation { margin: 3px 0 0; font-size: 11.5px; }
  .translation pre { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 240px; overflow: auto; margin: 0; padding: 8px 10px; border: 1px solid var(--line); border-radius: 6px; background: var(--raised); color: var(--bad); }

  .link { background: none; border: none; padding: 0; color: var(--accent); cursor: pointer; text-align: left; font: inherit; }
  .link:hover { text-decoration: underline; }
  footer { display: flex; align-items: center; gap: 12px; padding: 10px 20px 14px; border-top: 1px solid var(--line); }
  footer .dim { font-size: 11.5px; flex: 1; }
  p[role="alert"] { margin: 8px 20px; color: var(--bad); }
  footer button { white-space: nowrap; }
  footer .finish, footer .primary:only-child { margin-left: auto; }
</style>
