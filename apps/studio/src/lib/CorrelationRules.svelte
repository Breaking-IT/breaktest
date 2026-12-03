<script lang="ts">
  // The predefined correlation rules: the built-in ones (switched on or off) and the user's or
  // the open project's own (added, edited, deleted, tried on sample text). A HAR import uses the
  // built-in rules, then the user's, then the project's.
  import type { Backend, StoredRules } from "./backend";
  import Dropdown from "./Dropdown.svelte";
  import { blankRule, deleteRule, filterList, putRule, readRuleFile, ruleFileData, ruleList, ruleProblems, setEnabled, variableName, type RuleDef, type RuleFile, type RuleRow } from "./correlation-rules";

  let { api, project = null, onClose }: { api: Backend; project?: string | null; onClose: () => void } = $props();

  let builtin = $state<RuleFile>({ groups: [] });
  let files = $state<Record<"user" | "project", { path: string; file: RuleFile; saved: string } | null>>({ user: null, project: null });
  let scope = $state<"user" | "project">("user");
  let search = $state("");
  let problem = $state("");
  let status = $state("");
  let loading = $state(true);
  let collapsed = $state<Record<string, boolean>>({});

  // The rule being looked at, and the form when it is one of the scope's own.
  let selectedId = $state<string | null>(null);
  let draft = $state<RuleDef | null>(null);
  let draftGroup = $state("");
  let draftOf = $state<string | undefined>(undefined);
  let sample = $state("");
  let matches = $state<string[] | null>(null);
  let testProblem = $state("");

  const current = $derived(files[scope]);
  const own = $derived(current?.file ?? { groups: [] });
  const list = $derived(ruleList(builtin, own));
  const shown = $derived(filterList(list, search));
  const rows = $derived(list.flatMap((g) => g.rows.map((row) => ({ ...row, group: g.name }))));
  const selected = $derived(rows.find((r) => r.rule.id === selectedId) ?? null);
  const dirty = $derived(!!current && JSON.stringify(ruleFileData(current.file)) !== current.saved);
  const groupNames = $derived([...new Set(list.map((g) => g.name))]);
  const takenIds = $derived(new Set(rows.map((r) => r.rule.id).filter((id) => id !== draftOf)));
  const problems = $derived(draft ? ruleProblems(draft, draftGroup, takenIds) : []);
  const enabledCount = $derived(rows.filter((r) => r.enabled).length);

  async function load() {
    loading = true;
    try {
      const set = await api.rulesLoad(project);
      builtin = readRuleFile(set.builtin);
      const broken: string[] = [];
      const entry = (stored: StoredRules) => {
        const file = readRuleFile(stored.data);
        // A file that could not be read starts out as changed, so Save can write a new one over it.
        if (stored.error) broken.push(stored.error);
        return { path: stored.path, file, saved: stored.error ? "" : JSON.stringify(ruleFileData(file)) };
      };
      files = { user: entry(set.user), project: set.project ? entry(set.project) : null };
      if (broken.length) problem = broken.join(" ");
    } catch (error) {
      problem = String(error);
    }
    loading = false;
  }
  void load();

  function update(next: RuleFile) {
    if (current) files[scope] = { ...current, file: next };
  }

  async function pick(row: RuleRow & { group: string }) {
    if (draft && draftChanged() && !(await confirmDiscard())) return;
    selectedId = row.rule.id;
    matches = null;
    testProblem = "";
    if (row.builtin) {
      draft = null;
    } else {
      draft = { extractorType: "REGEX", responseField: "BODY", ...row.rule };
      draftGroup = row.group;
      draftOf = row.rule.id;
    }
  }

  function draftChanged(): boolean {
    if (!draft) return false;
    const original = rows.find((r) => r.rule.id === draftOf);
    return !original || JSON.stringify({ extractorType: "REGEX", responseField: "BODY", ...original.rule }) !== JSON.stringify(draft) || original.group !== draftGroup;
  }

  function confirmDiscard(): Promise<boolean> {
    return api.confirm({ title: "Leave this rule without applying your changes?", confirm: "Discard changes", cancel: "Keep editing", danger: true });
  }

  function add(copyOf?: RuleDef, group?: string) {
    const taken = new Set(rows.map((r) => r.rule.id));
    if (copyOf) {
      let id = `${copyOf.id}-copy`;
      for (let n = 2; taken.has(id); n++) id = `${copyOf.id}-copy-${n}`;
      draft = { extractorType: "REGEX", responseField: "BODY", ...copyOf, id, name: `${copyOf.name} (copy)` };
      delete draft.enabled;
    } else draft = blankRule(taken);
    draftGroup = group ?? (scope === "project" ? "Project" : "Custom");
    draftOf = undefined;
    selectedId = null;
    matches = null;
  }

  function apply() {
    if (!draft || problems.length) return;
    const rule: RuleDef = { ...draft, name: draft.name.trim() || draft.id };
    if ((rule.extractorType ?? "REGEX") === "JSON_PATH") delete rule.template;
    if (!rule.maxMatches) delete rule.maxMatches;
    update(putRule(own, draftGroup.trim(), rule, draftOf));
    draftOf = rule.id;
    selectedId = rule.id;
    status = "Applied; Save writes the file";
  }

  async function remove() {
    if (!draftOf || !(await api.confirm({ title: `Delete the rule ${draftOf}?`, message: "Save writes the change.", confirm: "Delete", danger: true }))) return;
    update(deleteRule(own, draftOf));
    draft = null;
    draftOf = undefined;
    selectedId = null;
  }

  async function test() {
    const rule = draft ?? selected?.rule;
    if (!rule) return;
    testProblem = "";
    matches = null;
    try {
      matches = await api.rulesTest(rule, sample);
    } catch (error) {
      testProblem = String(error);
    }
  }

  async function save() {
    if (!current) return;
    if (draft && draftChanged() && !(await confirmDiscard())) return;
    problem = "";
    try {
      const data = ruleFileData(current.file);
      const path = await api.rulesSave(scope, project, data);
      files[scope] = { ...current, path, saved: JSON.stringify(data) };
      status = `Saved ${path}`;
    } catch (error) {
      problem = String(error);
    }
  }

  async function close() {
    const unsaved = (["user", "project"] as const).some((s) => files[s] && JSON.stringify(ruleFileData(files[s]!.file)) !== files[s]!.saved);
    if (unsaved && !(await api.confirm({ title: "Close without saving your rule changes?", confirm: "Close without saving", danger: true }))) return;
    onClose();
  }

  async function switchScope(next: "user" | "project") {
    if (next === scope) return;
    if (draft && draftChanged() && !(await confirmDiscard())) return;
    scope = next;
    draft = null;
    selectedId = null;
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={close}>
  <div class="dialog" role="dialog" aria-labelledby="rules-title" tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={(e) => e.key === "Escape" && close()}>
    <header>
      <h3 id="rules-title">Correlation rules</h3>
      <div class="scopes" role="tablist">
        <button role="tab" class:on={scope === "user"} aria-selected={scope === "user"} onclick={() => switchScope("user")}>My rules</button>
        <button role="tab" class:on={scope === "project"} aria-selected={scope === "project"} disabled={!files.project} title={files.project ? files.project.path : "Open a project to keep rules with it"} onclick={() => switchScope("project")}>This project</button>
      </div>
    </header>
    <p class="dim small intro">
      A HAR import uses the built-in rules, then your rules (all projects), then the open project's.
      {scope === "user" ? "Your rules and the rules you switch off are kept in" : "This project's rules and switches are kept in"}
      <span class="mono">{current?.path ?? "…"}</span>.
    </p>

    <div class="main">
      <section class="list">
        <div class="tools">
          <input placeholder="Search rules" bind:value={search} />
          <button onclick={() => update(setEnabled(own, rows, true))} title="Switch every rule on">All on</button>
          <button onclick={() => update(setEnabled(own, rows, false))} title="Switch every rule off">All off</button>
        </div>
        {#if loading}<p class="dim pad">Reading rules…</p>{/if}
        <ul class="groups">
          {#each shown as group (group.name)}
            {@const on = group.rows.filter((r) => r.enabled).length}
            <li>
              <div class="group">
                <button class="ghost expand" aria-expanded={!collapsed[group.name]} aria-label={`${collapsed[group.name] ? "Expand" : "Collapse"} ${group.name}`} onclick={() => (collapsed[group.name] = !collapsed[group.name])}>{collapsed[group.name] ? "▸" : "▾"}</button>
                <input type="checkbox" aria-label={`All rules of ${group.name}`} checked={on === group.rows.length} indeterminate={on > 0 && on < group.rows.length} onchange={(e) => update(setEnabled(own, group.rows, e.currentTarget.checked))} />
                <b>{group.name}</b><span class="dim small">{on}/{group.rows.length}</span>
                <span class="spacer"></span>
                <button class="ghost small" onclick={() => update(setEnabled(own, group.rows, true))}>All</button>
                <button class="ghost small" onclick={() => update(setEnabled(own, group.rows, false))}>None</button>
              </div>
              {#if !collapsed[group.name]}
                <ul class="rules">
                  {#each group.rows as row (row.rule.id)}
                    <li class:picked={row.rule.id === selectedId}>
                      <input type="checkbox" aria-label={`Use ${row.rule.name}`} checked={row.enabled} onchange={(e) => update(setEnabled(own, [row], e.currentTarget.checked))} />
                      <button class="ghost rule" onclick={() => pick({ ...row, group: group.name })}>
                        <span>{row.rule.name || row.rule.id}</span>
                        <span class="mono dim small">${"{"}{row.rule.variableName}{"}"}</span>
                        {#if !row.builtin}<span class="badge">{row.overridden ? "replaces built-in" : "own"}</span>{/if}
                      </button>
                    </li>
                  {/each}
                </ul>
              {/if}
            </li>
          {/each}
        </ul>
        <p class="dim small pad">{enabledCount} of {rows.length} rules on</p>
      </section>

      <section class="detail">
        {#if draft}
          <h4>{draftOf ? "Edit rule" : "New rule"}</h4>
          <div class="form">
            <label><span>Group</span><input list="rule-groups" bind:value={draftGroup} /></label>
            <datalist id="rule-groups">{#each groupNames as name (name)}<option value={name}></option>{/each}</datalist>
            <label><span>Name</span><input bind:value={draft.name} oninput={() => { if (!draftOf && draft) draft.variableName = variableName(draft.name); }} /></label>
            <label><span>Id</span><input class="mono" bind:value={draft.id} /></label>
            <label><span>Variable</span><input class="mono" bind:value={draft.variableName} /></label>
            <label><span>Extractor</span><Dropdown aria-label="Extractor" value={draft.extractorType ?? "REGEX"} onchange={(v) => { if (draft) draft.extractorType = v as RuleDef["extractorType"]; }} options={[{ value: "REGEX", label: "Regular expression" }, { value: "JSON_PATH", label: "JSON path" }]} /></label>
            <label><span>Look in</span><Dropdown aria-label="Look in" value={draft.responseField ?? "BODY"} onchange={(v) => { if (draft) draft.responseField = v as RuleDef["responseField"]; }} options={[{ value: "BODY", label: "Response body" }, { value: "HEADERS", label: "Response headers" }]} /></label>
            <label class="wide"><span>{draft.extractorType === "JSON_PATH" ? "JSON path" : "Expression"}</span><textarea class="mono" rows="3" spellcheck="false" bind:value={draft.expression} placeholder={draft.extractorType === "JSON_PATH" ? "$.access_token" : "(?i)name=\"token\" value=\"([^\"]+)\""}></textarea></label>
            {#if draft.extractorType !== "JSON_PATH"}<label><span>Template</span><input class="mono" bind:value={draft.template} placeholder="$1$" /></label>{/if}
            <label><span>Maximum matches</span><input type="number" min="1" bind:value={draft.maxMatches} placeholder="1" /></label>
          </div>
          {#if problems.length}<ul class="bad small problems">{#each problems as p (p)}<li>{p}</li>{/each}</ul>{/if}
          <div class="actions">
            {#if draftOf}<button class="ghost bad-text" onclick={remove}>Delete</button>{/if}
            <span class="spacer"></span>
            <button onclick={apply} disabled={!!problems.length || !draftChanged()}>Apply</button>
          </div>
        {:else if selected}
          <h4>{selected.rule.name} <span class="badge">built-in</span></h4>
          <dl>
            <dt>Id</dt><dd class="mono">{selected.rule.id}</dd>
            <dt>Group</dt><dd>{selected.group}</dd>
            <dt>Variable</dt><dd class="mono">{selected.rule.variableName}</dd>
            <dt>Extractor</dt><dd>{selected.rule.extractorType === "JSON_PATH" ? "JSON path" : "Regular expression"}, in the response {selected.rule.responseField === "HEADERS" ? "headers" : "body"}</dd>
            <dt>Expression</dt><dd class="mono expr">{selected.rule.expression}</dd>
            {#if selected.rule.template && selected.rule.template !== "$1$"}<dt>Template</dt><dd class="mono">{selected.rule.template}</dd>{/if}
            {#if selected.rule.maxMatches}<dt>Maximum matches</dt><dd>{selected.rule.maxMatches}</dd>{/if}
          </dl>
          <p class="dim small">Built-in rules are read only: switch them off here, or copy one to change it.</p>
          <div class="actions"><span class="spacer"></span><button onclick={() => add(selected!.rule, selected!.group)}>Copy to {scope === "user" ? "my rules" : "this project"}</button></div>
        {:else}
          <p class="dim pad">Pick a rule to see it, or add one of your own.</p>
        {/if}

        {#if draft || selected}
          <fieldset class="try">
            <legend>Try on sample text</legend>
            <textarea class="mono" rows="5" spellcheck="false" bind:value={sample} placeholder={(draft ?? selected?.rule)?.responseField === "HEADERS" ? "Location: https://app.example.com/cb?code=abc123\nContent-Type: text/html" : "Paste a response body"}></textarea>
            <div class="actions">
              <button onclick={test} disabled={!sample.trim() || (!!draft && !!problems.length)}>Test rule</button>
              {#if matches}<span class:ok={matches.length} class="small">{matches.length ? `${matches.length} match${matches.length === 1 ? "" : "es"}` : "No match"}</span>{/if}
            </div>
            {#if testProblem}<p class="bad small">{testProblem}</p>{/if}
            {#if matches?.length}<ol class="matches mono small">{#each matches as value, i (i)}<li>{value}</li>{/each}</ol>{/if}
          </fieldset>
        {/if}
      </section>
    </div>

    <footer>
      <button onclick={() => add()} disabled={!current}>Add rule</button>
      {#if problem}<span class="bad small">{problem}</span>{:else if status}<span class="dim small">{status}</span>{/if}
      <span class="spacer"></span>
      <button class="ghost" onclick={close}>Close</button>
      <button class="primary" onclick={save} disabled={!dirty}>Save</button>
    </footer>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: rgb(0 0 0 / 0.4); display: grid; place-items: center; z-index: 10; }
  .dialog { width: min(1040px, 96vw); height: min(760px, 90vh); display: flex; flex-direction: column; background: var(--panel); border: 1px solid var(--line); border-radius: 12px; box-shadow: 0 18px 50px rgb(0 0 0 / 0.4); }
  header { display: flex; align-items: center; gap: 12px; padding: 14px 18px 6px; }
  h3 { margin: 0; flex: 1; }
  .scopes { display: flex; gap: 4px; }
  .scopes button.on { background: var(--select); font-weight: 600; }
  .intro { margin: 0 18px 8px; overflow-wrap: anywhere; }
  .main { flex: 1; min-height: 0; display: grid; grid-template-columns: minmax(300px, 1fr) minmax(320px, 1.1fr); border-top: 1px solid var(--line); border-bottom: 1px solid var(--line); }
  .list { display: flex; flex-direction: column; min-height: 0; border-right: 1px solid var(--line); }
  .tools { display: flex; gap: 6px; padding: 8px 10px; }
  .tools input { flex: 1; min-width: 0; }
  .groups { list-style: none; margin: 0; padding: 0 6px; overflow: auto; flex: 1; }
  .group { display: flex; align-items: center; gap: 6px; padding: 4px 2px; border-bottom: 1px solid var(--line); }
  .group button.small { font-size: 11px; padding: 1px 6px; }
  .expand { width: 20px; padding: 0; }
  .rules { list-style: none; margin: 0; padding: 0 0 4px 26px; }
  .rules li { display: flex; align-items: center; gap: 6px; border-radius: 6px; }
  .rules li.picked { background: var(--select); }
  .rule { display: flex; gap: 8px; align-items: baseline; flex: 1; min-width: 0; text-align: left; padding: 3px 4px; border: 0; background: transparent; }
  .rule span:first-child { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .badge { font-size: 10px; border: 1px solid var(--line); border-radius: 999px; padding: 0 6px; color: var(--dim); white-space: nowrap; font-weight: normal; }
  .detail { overflow: auto; padding: 10px 16px; user-select: text; }
  .detail h4 { margin: 4px 0 10px; display: flex; gap: 8px; align-items: center; }
  .form { display: grid; grid-template-columns: 1fr 1fr; gap: 8px 12px; }
  .form label { display: flex; flex-direction: column; gap: 3px; font-size: 12px; color: var(--dim); }
  .form label.wide { grid-column: 1 / -1; }
  .form input, .form textarea { color: var(--text); }
  textarea { width: 100%; box-sizing: border-box; resize: vertical; font-size: 12px; }
  dl { display: grid; grid-template-columns: auto 1fr; gap: 4px 12px; margin: 0 0 8px; font-size: 13px; }
  dt { color: var(--dim); }
  dd { margin: 0; overflow-wrap: anywhere; }
  .expr { white-space: pre-wrap; }
  .problems { margin: 8px 0 0; padding-left: 18px; }
  .actions { display: flex; align-items: center; gap: 8px; margin-top: 10px; }
  .try { border: 1px solid var(--line); border-radius: 8px; margin: 16px 0 0; padding: 8px 12px 10px; }
  legend { color: var(--dim); padding: 0 6px; }
  .matches { margin: 8px 0 0; padding-left: 22px; overflow-wrap: anywhere; }
  footer { display: flex; align-items: center; gap: 8px; padding: 10px 18px 14px; }
  .spacer { flex: 1; }
  .pad { padding: 8px 10px; margin: 0; }
  .small { font-size: 12px; }
  .ok { color: var(--ok); }
  .bad, .bad-text { color: var(--bad); }
</style>
