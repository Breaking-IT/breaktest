<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { timed, measure } from "./lib/perf";
  import { reconcile, outlineMemory, moveInOutline, removeFromOutline, duplicateInOutline, insertInOutline, toggleInOutline } from "./lib/outline-edit";
  import { backend, isPreview, isDesktop, nodeKey, fileNodes, type FileEntry, type Backend, type Checked, type EngineEvent, type ImportNote, type JmxImported, type OutlineNode, type Sample, type Summary, type Tick } from "./lib/backend";
  import { groupNotes, noteTarget } from "./lib/jmx-report";
  import { newTypeScriptProject } from "./lib/new-project";
  import { createIncluded, uninclude, type ManifestState } from "./lib/manifest-edit";
  import { elements, moveNode, insertNode, insertFileOf, planLevel, toggleEnabled, canDisable, tsContainer, TS_DISABLE, removeNode, duplicateNode, setDefaultProfile, newItemFile, type Placement } from "./lib/plan-edit";
  import Recordings from "./lib/Recordings.svelte";
  import PlanSearch from "./lib/PlanSearch.svelte";
  import FlagPanel from "./lib/FlagPanel.svelte";
  import { flagKeys, flagMarks, flagColor, newFlag, stepFlag, explorerOrder, elementKinds, type FlagSet } from "./lib/plan-flags";
  import { clearProjectIndex } from "./lib/yaml-refs";
  import type { PlanFile, SearchHit } from "./lib/search-plan";
  import Workspace from "./lib/Workspace.svelte";
  import Assistant from "./lib/Assistant.svelte";
  import { invoke } from "@tauri-apps/api/core";
  let assistantOpen = $state(true);
  let revision = $state(0);
  let agentRun = $state(false);
  let lastAgentEdit = $state<{before:string;after:string}|null>(null);
  import { listen } from "@tauri-apps/api/event";
  import {applyAgentEdit, reloadSaved, type AgentEdit, type ChatState} from "./lib/agent-chat";
  import { conflictQuestion, diskChanges, newConflicts, saveChecked, syncPoint, type Buffer } from "./lib/disk-sync";
  import { menuMove, runBlockedMessage } from "./lib/run-menu";
  import Editor from "./lib/Editor.svelte";
  import Outline from "./lib/Outline.svelte";
  import { explorerKey } from "./lib/outline-nav";
  import Inspector from "./lib/Inspector.svelte";
  import TypeScriptInspector from "./lib/TypeScriptInspector.svelte";
  import { isTypeScript, moveTypeScriptStep, removeTypeScriptStep, duplicateTypeScriptStep, addTypeScriptStep, setDefaultTypeScriptProfile, duplicateTypeScriptProfile, extractTypeScriptTransaction, nodeFrom, nodeNear, locateTypeScriptCall, addTypeScriptResponseRule } from "./lib/typescript-plan";
  import Results from "./lib/Results.svelte";
  import ValidationPanel from "./lib/ValidationPanel.svelte";
  import ValidationView from "./lib/ValidationView.svelte";
  import { applyAction, emptyValidation, errorsNotice, planChangedSince, Host, isCommand, lightState, NO_PICK, onErrorPolicy, pickAfter, pickIn, Publisher, readOptions, SnapshotGate, storeOptions, windowTitle, type Action, type PickRef, type ValidationCommand, type LogEvent, type ValidationState } from "./lib/validation-state";
  import { canDetach, closeValidationWindow, focusMainWindow, mainLink, openValidationWindow, type Link, type MainMessage } from "./lib/validation-link";
  import Dropdown from "./lib/Dropdown.svelte";
  import Palette, { type Command } from "./lib/Palette.svelte";
  import {inlineScriptFiles} from "./lib/script-storage";
  import HarWizard from "./lib/HarWizard.svelte";
  import CorrelationRules from "./lib/CorrelationRules.svelte";
  import { menuDispatcher, recentTarget } from "./lib/app-menu";
  import Backdrop from "./lib/Backdrop.svelte";
  import { readRecentPlans, storeRecentPlans, type RecentPlan } from "./lib/recent-plans";
  import type { EditorProject } from "./lib/yaml-refs";
  import { applyAddition, locateRequest, PLAN_CHANGED, type RequestEdit, type RequestEditResult } from "./lib/response-actions";
  import { showRequestTab } from "./lib/inspector-tab";

  let recentPlans = $state<RecentPlan[]>(readRecentPlans());
  let opening = $state(false);
  function forgetRecent(target: string) {
    recentPlans = recentPlans.filter((item) => item.path !== target);
    storeRecentPlans(recentPlans);
  }

  let api = $state.raw<Backend | undefined>();
  let yamlEditor = $state<Editor>();
  let workspace = $state<Workspace>();

  // The plan: the YAML text is the single source of truth for both views. In a project the
  // editor holds one of its files at a time: `path` and `text` are that file, `plan` is the
  // project's breaktest.yaml (or the plan file), and other files' unsaved text waits in `others`.
  let plan = $state<string | null>(null);
  let path = $state<string | null>(null);
  let activeFile = $state("");
  let others = $state<Record<string, { text: string; saved: string }>>({});
  let text = $state("");
  let savedText = $state("");
  // The text of the file in the editor that the explorer's tree was checked from; null when the
  // tree is not that of a text in the editor (another file just came in, or an explorer edit
  // changed the tree before its check).
  let checkedText = $state<string | null>("");
  // The text the explorer's tree shows: the checked text, or the text of an explorer edit whose
  // check is on its way.
  let outlineText = $state<string | null>("");
  // The items last shown of each file: a check that cannot read a file shows none of its items,
  // and those of the check after it get their uids (and so their expanded state) from these.
  let lastShown = $state.raw<OutlineNode[]>([]);
  // Not deeply reactive: a check replaces it whole, and its tree can be large.
  let checked = $state.raw<Checked>({ name: null, diagnostics: [], outline: [], tests: [] });
  let view = $state<"yaml" | "ui">("yaml");
  let searchOpen = $state(false);
  let onError = $state("plan");
  // The files beside the plan, for the explorer's file tree.
  let files = $state<FileEntry[]>([]);
  // Flags set by hand from the explorer's menu; they clear when the plan changes.
  let flags = $state<string[]>([]);
  // Pattern flags: they follow the plan as it changes, and are never saved.
  let flagSets = $state<FlagSet[]>([]);
  let flagsOpen = $state(false);
  let flagResults = $state<Record<number, { keys: string[]; error?: string }>>({});
  let selected = $state<OutlineNode | null>(null);
  let message = $state("");

  // The run the engine is on, or was on last: a validation shows in the validation window,
  // a load run in the dock.
  let runMode = $state<"validate" | "run" | null>(null);
  /** What the dock shows: the last load run, once there was one. */
  let dockMode = $state<"run" | null>(null);
  let running = $state(false);
  let csv = $state<string | null>(null);
  let engineInfo = $state("");
  let stopping = $state(false);
  let ticks = $state<Tick[]>([]);
  let summary = $state<Summary | null>(null);
  let logs = $state<string[]>([]);
  let exitCode = $state<number | null | undefined>(undefined);
  // The list of tests that Run drops down when the plan has more than one.
  let runMenuOpen = $state(false);
  const NONE: never[] = [];

  // The validation window. Its state lives here, in the window that owns the engine: the
  // floating panel shows it, and a detached window shows a copy that follows it
  // (validation-state.ts). Everything that changes it goes through `dispatch`.
  let validation = $state<ValidationState>(emptyValidation(readOptions(localStorage)));
  let validationOpen = $state(false);
  let validationDetached = $state(canDetach && localStorage.getItem("bt-validation-detached") === "1");
  /** The selected request, by its run and place in the results, while the window moves or is hidden. */
  let validationPick = $state<PickRef>(NO_PICK);
  let validationView = $state<ValidationView>();
  const currentPick = (): PickRef => ({ run: validation.run, index: validationView?.pickedIndex() ?? -1 });
  /** Counts the edits of the plan's text, and what it was when the validation shown started. */
  let planEdits = $state(0);
  let editsAtRun = 0;
  const publisher = new Publisher();
  /** The detached window's session: open from when this window opens it until it is back. */
  const host = new Host();
  let validationLink: Link<MainMessage> | undefined;
  /** A detached window asked for a snapshot and takes the actions that follow it. */
  let replicaLive = false;
  function dispatch(action: Action) {
    const run = validation.run;
    applyAction(validation, action);
    validationPick = pickAfter(validationPick, action, run, validation.run);
    // A new run is of the plan as it is now.
    if (validation.run !== run || action.type === "reset") editsAtRun = planEdits;
    // The detached window gets the results as light rows: their bodies stay here.
    if (replicaLive && host.session !== null) void validationLink?.send(publisher.actions(host.session, [action]));
  }
  // One snapshot at a time, however often the detached window asks.
  const snapshots = new SnapshotGate(() => {
    if (host.session === null || !validationLink) return { seq: publisher.seq };
    const message = publisher.snapshot(host.session, lightState(validation), pickIn(validation, validationPick));
    return { seq: message.seq, done: validationLink.send(message) };
  });
  // What the engine reports comes in one message each; the list takes them a few at a time.
  let eventQueue: (EngineEvent | LogEvent)[] = [];
  let flushTimer: ReturnType<typeof setTimeout> | undefined;
  let lastFlush = 0;
  const FLUSH_MS = 40;
  function queueValidation(event: EngineEvent | LogEvent) {
    eventQueue.push(event);
    // Not only a timer: a window behind another may run its timers late, and then the next
    // event takes the waiting ones along.
    const wait = FLUSH_MS - (performance.now() - lastFlush);
    if (wait <= 0) flushValidation();
    else flushTimer ??= setTimeout(flushValidation, wait);
  }
  function flushValidation() {
    clearTimeout(flushTimer); flushTimer = undefined;
    lastFlush = performance.now();
    if (!eventQueue.length) return;
    const events = eventQueue;
    eventQueue = [];
    dispatch({ type: "events", events });
  }
  function setDetached(on: boolean) {
    validationDetached = on;
    localStorage.setItem("bt-validation-detached", on ? "1" : "0");
    // What a window of the session before still sends is not taken.
    if (on) host.open();
    else { host.close(); replicaLive = false; snapshots.reset(); }
  }
  /** Shows the validation window: the floating panel, or the window of its own. */
  function openValidation() {
    if (path === null) return;
    if (!validationDetached) { validationOpen = true; return; }
    // The preview's second tab stays where it is; the desktop window comes to the front.
    if (isPreview && replicaLive) return;
    void openValidationWindow(windowTitle(validation.planName)).catch((error) => { message = String(error); setDetached(false); validationOpen = true; });
  }
  function closeValidation() {
    validationPick = currentPick();
    validationOpen = false;
  }
  function toggleValidation() {
    if (validationOpen && !validationDetached) closeValidation();
    else openValidation();
  }
  function detach() {
    validationPick = currentPick();
    setDetached(true);
    validationOpen = false;
    void openValidationWindow(windowTitle(validation.planName)).catch((error) => { message = String(error); setDetached(false); validationOpen = true; });
  }
  /** The detached window comes back as the floating panel: asked for there, or closed. */
  function reattach(pick: PickRef) {
    if (!validationDetached) return;
    setDetached(false);
    validationPick = pick;
    validationOpen = path !== null;
    void closeValidationWindow().catch(() => {});
  }
  /** An edit of a request asked for in the floating panel: one that shows the request in the
   * editor hides the panel, which is in front of it. */
  async function editFromPanel(edit: RequestEdit): Promise<RequestEditResult> {
    const result = await editRequest(edit);
    if (result.ok && edit.show) closeValidation();
    return result;
  }
  /** What the detached window sends: only of the session that is open. The browser preview's
   * second tab is opened by hand, and its first hello detaches. */
  function wireCommand(command: unknown) {
    if (!isCommand(command)) return;
    const verdict = host.admit(command, isPreview && canDetach);
    if (verdict === "ignore") return;
    if (verdict === "join") setDetached(true);
    handleCommand(command);
  }
  /** What the user does in the validation window, here or in the detached one. */
  function handleCommand(command: ValidationCommand) {
    switch (command.type) {
      case "start": void start(true); break;
      case "stop": void stop(); break;
      case "options":
        storeOptions(localStorage, command.options);
        dispatch({ type: "patch", fields: { options: command.options } });
        break;
      case "navigate": {
        const item = validation.samples[command.index];
        if (!item || "flow" in item || !item.sourcePath) break;
        navigateSample(item);
        if (validationDetached) void focusMainWindow().catch(() => {});
        else closeValidation();
        break;
      }
      case "hello":
        if (host.session === null) break;
        replicaLive = true;
        if (validationOpen) closeValidation();
        snapshots.request(command.client, command.have);
        break;
      case "bye": reattach(NO_PICK); break;
      case "details": {
        // The whole result, which the detached window has only the light row of.
        const item = command.run === validation.run ? validation.samples[command.index] : undefined;
        const sample = item && !("flow" in item) ? ($state.snapshot(item) as Sample) : null;
        void validationLink?.send({ kind: "details", run: command.run, index: command.index, sample });
        break;
      }
      case "edit": {
        const { id, edit } = command;
        void editRequest(edit).catch((error): RequestEditResult => ({ ok: false, message: String(error) })).then((result) => {
          void validationLink?.send({ kind: "reply", id, result });
          // The request shows in the editor: that is in this window.
          if (result.ok && edit.show) void focusMainWindow().catch(() => {});
        });
        break;
      }
      case "attach": reattach({ run: command.run, index: command.pick }); break;
    }
  }
  // The validation window names the plan and knows when the engine is busy with a load run.
  $effect(() => {
    const fields = { planName: checked.name ?? fileName, planPath: plan, busy: running && runMode !== "validate" };
    untrack(() => {
      const changed = Object.fromEntries(Object.entries(fields).filter(([key, value]) => validation[key as keyof typeof fields] !== value));
      if (Object.keys(changed).length) dispatch({ type: "patch", fields: changed });
    });
  });
  // The results are of the plan as it was when the run started: an edit since is said there.
  $effect(() => {
    const edits = planEdits;
    untrack(() => {
      const stale = planChangedSince(validation, editsAtRun, edits);
      if (stale !== validation.stale) dispatch({ type: "patch", fields: { stale } });
    });
  });
  // "Fix 2 errors first" follows the plan's errors, and goes when there are none left.
  let noticeOfErrors = false;
  $effect(() => {
    const notice = errorsNotice(errors.length);
    untrack(() => {
      if (!noticeOfErrors) return;
      // A run that started meanwhile took the notice away.
      if (!validation.notice) noticeOfErrors = false;
      else if (validation.notice !== notice) { noticeOfErrors = notice !== ""; dispatch({ type: "patch", fields: { notice } }); }
    });
  });
  // Another plan: the results of the one before are not its results.
  let validationPlan: string | null = null;
  $effect(() => {
    const current = plan;
    untrack(() => {
      if (current === validationPlan) return;
      validationPlan = current;
      if (!(running && runMode === "validate")) dispatch({ type: "clear" });
      if (current === null) validationOpen = false;
    });
  });
  const lastSummary = $derived(runMode === "validate" ? validation.summary : summary);

  async function syncAgent() {
    if (!isDesktop || !path) return;
    // A TypeScript project: the agent reads and edits the files on disk, so they are saved first
    // (as before a run).
    if (plan && isTypeScript(plan) && dirty && !(await save())) throw new Error(message || "The project could not be saved");
    await invoke("bridge_publish", { snapshot: snapshotNow() });
  }
  /** The name of a file of the plan as the user knows it: relative to the project folder. */
  const nameOf = (file: string) => (base && file.startsWith(`${base}/`) ? file.slice(base.length + 1) : file.split(/[\\/]/).pop() ?? file);
  // Conflicts asked about, by file, with the text on disk then: not asked again for that text.
  const askedConflicts = new Map<string, string>();
  let diskPoint = "";
  let diskSyncing: Promise<void> | null = null;
  let diskAgain: boolean | null = null;
  /** Reads the files in the editor again after the chat agent of a TypeScript project changed
   * files on disk: a buffer without unsaved changes takes the new text (the file in the editor
   * through an edit, which Undo takes back), the outline is checked again, and a buffer with
   * unsaved changes is only replaced when the user says so, once the turn has ended. */
  function syncFromDisk(ended: boolean) {
    if (diskSyncing) { diskAgain = (diskAgain ?? false) || ended; return; }
    diskSyncing = (async () => {
      try { await syncOnce(ended); } catch (error) { message = String(error); }
      finally {
        diskSyncing = null;
        if (diskAgain !== null) { const again = diskAgain; diskAgain = null; syncFromDisk(again); }
      }
    })();
  }
  async function syncOnce(ended: boolean) {
    if (!api || !plan || !path || !isTypeScript(plan)) return;
    const shown = path, project = plan;
    const buffers: Record<string, Buffer> = { ...Object.fromEntries(Object.entries(others).map(([file, o]) => [file, { text: o.text, saved: o.saved }])), [shown]: { text, saved: savedText } };
    // Read without taking the text as the base of the next save: a kept conflict must still
    // be refused when it is saved.
    const changes = await diskChanges(buffers, (file) => invoke<string>("read_file", { path: file }));
    if (plan !== project) return;
    let changedAny = false;
    /** Puts the text on disk in the buffer of `file`, if it is still the one that was compared. */
    const load = async (file: string, expected: Buffer) => {
      const fresh = await api!.readFile(file);
      if (file === path) {
        if (text !== expected.text || savedText !== expected.saved) return;
        const before = text;
        changed(fresh); savedText = fresh;
        // Chat's "Undo edit" takes it back, as it does an edit made through MCP.
        lastAgentEdit = { before, after: fresh };
      } else {
        const now = others[file];
        if (!now || now.text !== expected.text || now.saved !== expected.saved) return;
        others[file] = { text: fresh, saved: fresh };
      }
      changedAny = true;
    };
    for (const file of Object.keys(changes.reload)) await load(file, buffers[file]);
    for (const [file, disk] of Object.entries(changes.settled)) {
      await api.readFile(file);
      if (file === path && text === disk) savedText = disk;
      else if (others[file]?.text === disk) others[file] = { text: disk, saved: disk };
    }
    const conflicts = newConflicts(changes.conflicts, askedConflicts);
    if (conflicts.length && !ended) message = `${conflicts.map(nameOf).join(", ")} changed on disk while you have unsaved edits; Studio asks when the chat has finished`;
    if (ended) for (const file of conflicts) {
      askedConflicts.set(file, changes.conflicts[file]);
      if (await api.confirm(conflictQuestion(nameOf(file)))) await load(file, buffers[file]);
      else message = `Kept your unsaved edits in ${nameOf(file)}; the chat's version is on disk`;
    }
    if (changedAny) { message = "Files changed by chat reloaded"; clearTimeout(checkTimer); void recheck(); }
    void refreshFiles();
  }
  /** What the agent bridge sees: the plan, the file in the editor and its live text, and the
   * unsaved text of the project's other files. */
  function snapshotNow() {
    const dirtyFiles = Object.fromEntries(Object.entries(others).filter(([, o]) => o.text !== o.saved).map(([file, o]) => [file, o.text]));
    return { path: plan, file: path, text, dirtyFiles, revision, selected, checked, validation: { samples: validation.samples.slice(-100), logs: (runMode === "validate" ? validation.logs : logs).slice(-100), summary: lastSummary, running, agent: agentRun, mode: runMode } };
  }
  $effect(() => {
    if (!isDesktop || !path) return;
    const snapshot = snapshotNow();
    const timer = setTimeout(() => { void invoke("bridge_publish", { snapshot }).catch(error => { message = String(error); }); }, 100);
    return () => clearTimeout(timer);
  });
  onMount(() => {
    if (!isDesktop) return;
    let disposed = false;
    const removers: (() => void)[] = [];
    const keep = (off: () => void) => { if (disposed) off(); else removers.push(off); };
    void listen<AgentEdit>("bt-agent-edit", async ({payload: edit}) => {
      const before = text;
      let applied = false;
      try {
        const next = applyAgentEdit(plan, before, edit, path);
        changed(next);
        applied = true;
        lastAgentEdit = {before, after: next};
        await invoke("bridge_resolve", {id:edit.id,status:"accepted",current:before,revision});
        message = "Updated by chat";
      } catch (error) {
        if (applied && path === (edit.file ?? edit.path) && text === edit.text) { changed(before); lastAgentEdit = null; }
        message = String(error);
        void invoke("bridge_resolve", {id:edit.id,status:"rejected",current:before,revision}).catch(() => {});
      }
    }).then(keep);
    // The agent saved project files that are not in the editor: show them as they are now.
    void listen<{path:string;files:string[]}>("bt-agent-files", async ({payload}) => {
      if (payload.path !== plan || !api) return;
      // Read the saved files again rather than dropping their buffers: the plan's buffer is
      // what a flow file's screen reads its profiles and tests from.
      await reloadSaved(others, payload.files, (file) => api!.readFile(file));
      // The file in the editor too, when it has no unsaved change (the agent writes the
      // manifest shown here when it adds a file to `include`).
      const shown = path;
      if (shown && payload.files.includes(shown) && text === savedText) {
        try {
          const fresh = await api.readFile(shown);
          if (path === shown && text === savedText && fresh !== text) { changed(fresh); savedText = fresh; }
        } catch { /* gone: the next check says so */ }
      }
      clearTimeout(checkTimer); void recheck(); void refreshFiles();
    }).then(keep);
    void listen<{path:string;result:{state:string;events:any[];exit:string|null}}>("bt-agent-validation", ({payload}) => {
      if (payload.path !== plan) return;
      const result = payload.result;
      // The chat's validation shows in the validation window, which is not opened for it:
      // Results in the top bar shows it.
      runMode = "validate"; agentRun = true;
      running = result.state === "running" || result.state === "draining";
      dispatch({
        type: "replace",
        samples: result.events.filter(e=>e.type==="sample"||e.type==="flow").map(e=>e.type==="flow"?{flow:e.name}:e),
        summary: [...result.events].reverse().find(e=>e.type==="summary") ?? null,
        logs: result.events.filter(e=>e.type==="stderr"||e.type==="stdout").map(e=>e.message),
        running,
        phase: running ? "Validating from chat…" : "Validation from chat finished",
        exitCode: running ? null : result.exit?.includes("status: 0") ? 0 : 1,
      });
    }).then(keep);
    void listen<string>("menu", ({ payload }) => menuAction(payload)).then(keep);
    void listen<ChatState>("bt-agent-chat", ({payload}) => {
      if (payload.path === plan && !payload.running && agentRun && running) {
        running = false;
        dispatch({ type: "patch", fields: { running: false, phase: "Agent finished; last validation output shown" } });
      }
      // A TypeScript project's agent edits files on disk: read them again when a tool call has
      // finished and when the turn ends.
      if (payload.path === plan && isTypeScript(plan)) {
        const point = syncPoint(payload.turns.at(-1), payload.running);
        if (point !== diskPoint) { diskPoint = point; syncFromDisk(!payload.running); }
      }
    }).then(keep);
    return () => {disposed = true;for(const off of removers)off();};
  });

  // Appearance: follow the system, or a choice kept between sessions.
  type Theme = "system" | "light" | "dark";
  let theme = $state<Theme>((localStorage.getItem("bt-theme") as Theme) ?? "system");
  $effect(() => {
    if (theme === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = theme;
    localStorage.setItem("bt-theme", theme);
  });
  function nextTheme() {
    theme = theme === "system" ? "light" : theme === "light" ? "dark" : "system";
  }

  let palette = $state(false);
  let importing = $state(false);
  let rulesOpen = $state(false);
  let recordingsOpen = $state(false);
  // A recording to start the import with: one given on the command line.
  let importFrom = $state<string | null>(null);
  let notes = $state<string[]>([]);
  // The report of the JMX opened last, and whether its sheet is showing.
  let jmx = $state<(JmxImported & { source: string }) | null>(null);
  let jmxOpen = $state(false);
  // Coding-agent CLIs on PATH, and the one-shot script translations of the open JMX report.
  let agents = $state<string[]>([]);
  let translator = $state("");
  let translations = $state<Record<string, { status: "running" | "done" | "failed"; message?: string }>>({});
  let translating = $derived(Object.values(translations).some((t) => t.status === "running"));
  let ready = $state(false);
  let help = $state(false);

  const dirty = $derived(text !== savedText || Object.values(others).some((o) => o.text !== o.saved));
  const root = $derived(checked.root ?? null);
  /** The folder files are named from: the project folder, or the folder of a plan file. */
  const base = $derived(root ?? (plan?.replace(/[\\/]?[^\\/]*$/, "") ?? ""));
  /** The explorer's tree: the plan's outline, then the files beside it. */
  const fileTree = $derived(fileNodes(files));
  const tree = $derived([...checked.outline.filter((n) => n.kind !== "file"), ...fileTree]);
  /** Absolute path of a file of the open plan: relative to its folder, empty for the plan. */
  function absOf(file: string): string {
    return file ? (base ? `${base}/${file}` : file) : plan!;
  }
  /** The name of an absolute path relative to the plan's folder, empty for the plan file. */
  function fileOf(abs: string): string | null {
    if (abs === plan) return "";
    return base && abs.startsWith(`${base}/`) ? abs.slice(base.length + 1) : null;
  }
  // YAML editor integration: the editor reads other files of the plan for hover and completion,
  // and go-to-definition opens them here.
  const editorProject = $derived<EditorProject | undefined>(api && plan ? {
    file: activeFile, mainLabel: plan.split(/[\\/]/).pop(),
    files: (function all(list: FileEntry[]): string[] { return list.flatMap((f) => f.dir ? all(f.children) : [absOf(f.path) === plan ? "" : f.path]); })(files),
    read: (file) => file === activeFile ? Promise.resolve(text) : others[absOf(file)] ? Promise.resolve(others[absOf(file)].text) : api!.readFile(absOf(file)),
    // A saved file is read again only when the listing says it changed on disk.
    stamp: (file) => {
      if (file === activeFile || others[absOf(file)]) return undefined;
      const entry = savedFiles.get(file);
      return entry?.modified != null ? `${absOf(file)}|${entry.size}|${entry.modified}` : undefined;
    },
    open: async (file, line) => { try { await switchFile(absOf(file) === plan ? "" : file); queueMicrotask(() => yamlEditor?.goToLine(line)); } catch (error) { message = String(error); } },
  } : undefined);
  /** The listed files by path, with their size and time of change. */
  const savedFiles = $derived(new Map((function all(list: FileEntry[]): [string, FileEntry][] { return list.flatMap((f) => f.dir ? all(f.children) : [[absOf(f.path) === plan ? "" : f.path, f] as [string, FileEntry]]); })(files)));
  async function refreshFiles() {
    if (!api || plan === null) return;
    try { files = await api.listFiles(base); } catch { files = []; }
  }
  // A file picked in the file tree shows as text in either mode.
  const textView = $derived(view === "yaml" || selected?.kind === "file");
  const activeDiagnostics = $derived(checked.diagnostics.filter((d) => d.file === path));
  const errors = $derived(checked.diagnostics.filter((d) => d.severity === "error"));
  const warnings = $derived(checked.diagnostics.filter((d) => d.severity === "warning"));
  const fileName = $derived(activeFile || (plan?.split(/[\\/]/).pop() ?? ""));
  const mod = navigator.platform.includes("Mac") ? "⌘" : "Ctrl+";

  function findNode(nodes: OutlineNode[], key: string): OutlineNode | null {
    for (const node of nodes) {
      if (nodeKey(node) === key) return node;
      const inside = findNode(node.children, key);
      if (inside) return inside;
    }
    return null;
  }

  function flatten(nodes: OutlineNode[], trail = ""): { node: OutlineNode; trail: string }[] {
    return nodes.flatMap((node) => [{ node, trail }, ...flatten(node.children, trail ? `${trail} › ${node.label}` : node.label)]);
  }

  let checkTimer: ReturnType<typeof setTimeout> | undefined;
  let checkRound = 0;
  function changed(next: string) {
    // The editor hands back the text it was given: nothing changed, nothing to check.
    if (next === text) return;
    flags = []; revision++; planEdits++;
    text = next;
    checkRound++;
    clearTimeout(checkTimer);
    checkTimer = setTimeout(recheck, 120);
  }

  // One check at a time: a check asked for while one runs waits for it, and then one more runs
  // for the text as it is by then. A check of text that changed meanwhile is dropped.
  let checking: Promise<void> | null = null;
  let checkAgain = false;
  function recheck(): Promise<void> {
    if (checking) { checkAgain = true; return checking; }
    checking = (async () => {
      try { do { checkAgain = false; await checkOnce(); } while (checkAgain); }
      finally { checking = null; }
    })();
    return checking;
  }

  async function checkOnce() {
    if (!api || path === null || plan === null) return;
    const round = checkRound;
    const snapshot = text, file = path;
    const buffers: Record<string, string> = { [file]: snapshot };
    for (const [other, buffer] of Object.entries(others)) if (buffer.text !== buffer.saved) buffers[other] = buffer.text;
    let start = performance.now();
    const result = await api.check(plan, buffers);
    measure("check", start);
    if (round !== checkRound || path !== file) return; // the text changed: its own check follows
    start = performance.now();
    // Only nodes that changed are new objects: the explorer redraws those rows only.
    checked = { ...result, outline: timed("reconcile", () => reconcile(checked.outline, result.outline, lastShown)) };
    lastShown = outlineMemory(lastShown, checked.outline);
    checkedText = outlineText = snapshot;
    // A scroll to an element waited for the lines of this text.
    if (pendingLine && view === "yaml") {
      const node = findNode(checked.outline, pendingLine.key), focus = pendingLine.focus;
      pendingLine = null;
      if (node) queueMicrotask(() => yamlEditor?.goToLine(node.line, focus));
    }
    // Keep the selection on the same item when the text around it changed.
    if (selected) selected = findNode(tree, nodeKey(selected));
    await tick();
    measure("render-check", start);
  }

  /** Whether the explorer's tree is that of the text in the editor: checked, or changed along
   * with the text by an explorer edit. Explorer edits need it. */
  const outlineCurrent = () => text === checkedText || text === outlineText;

  /** Edits made in the explorer, one after the other. */
  let editQueue: Promise<unknown> = Promise.resolve();
  function queued(edit: () => Promise<void>): Promise<void> {
    const next = editQueue.then(edit, edit);
    editQueue = next.catch(() => {});
    return next;
  }
  /** The next frame, painted; in a hidden window (no frames) a moment. */
  const painted = () => new Promise<void>((resolve) => {
    let done = false;
    const go = () => { if (!done) { done = true; setTimeout(resolve, 0); } };
    requestAnimationFrame(go); setTimeout(go, 50);
  });
  /** Shows an explorer edit: the tree changed as the edit changed it right away, then (after
   * that is painted) the new text in the editor and forms; the check of the text follows and
   * corrects what the tree here could not know (lines, labels). */
  async function showEdit(next: string, outline: OutlineNode[] | null, select?: { file?: string; path: string[] } | null, restore = "") {
    // A check of the text before this edit, still on its way, must not put its tree back.
    checkRound++;
    // One undo step of its own, in the file it changed; undo from the explorer goes there.
    yamlEditor?.isolateNextChange();
    explorerEdit = { file: activeFile, key: restore };
    explorerRedo = null;
    if (outline) {
      checked = { ...checked, outline };
      // The tree is now that of `next`, no longer that of the checked text (undo goes back to
      // that text before this edit's check returns: the tree is not its tree).
      checkedText = null;
      outlineText = next;
      if (select !== undefined) outlineSelected = select ? nodeKey(select) : "";
      await painted();
    }
    const start = performance.now();
    // An edit that leaves the text as it was schedules no check; the tree still needs one.
    if (next === text) { clearTimeout(checkTimer); checkTimer = setTimeout(recheck, 0); }
    changed(next);
    if (select) selected = findNode(tree, nodeKey(select)) ?? selected;
    else if (select === null) selected = null;
    outlineSelected = null;
    await tick();
    measure("render-text", start);
  }
  /** The explorer's selection while an edit is shown in the tree before the text follows. */
  let outlineSelected = $state<string | null>(null);

  /** The last explorer edit (its file, and the key of the element to select once it is undone)
   * and the last one undone: undo and redo from the explorer go to that file first. */
  let explorerEdit: { file: string; key: string } | null = null;
  let explorerRedo: { file: string; key: string } | null = null;
  let outlineView = $state<Outline>();
  /** The status message that offers Undo (a removal from the explorer), while it does:
   * "Removed <label> — Undo", then the rest of the message. */
  let undoOffer = $state<{ message: string; head: string } | null>(null);
  let undoOfferTimer: ReturnType<typeof setTimeout> | undefined;
  function offerUndo(head: string, rest: string) {
    const offer = { message: head + rest, head };
    message = offer.message;
    undoOffer = offer;
    clearTimeout(undoOfferTimer);
    undoOfferTimer = setTimeout(() => { if (undoOffer === offer) undoOffer = null; }, 8000);
  }

  /** Cmd+Z / Shift+Cmd+Z in the explorer, or Undo in the status bar: undoes (redoes) the last
   * edit as the editor does, in the file of the last explorer edit, then selects the element
   * that came back and leaves the keyboard in the explorer. */
  function undoFromExplorer(redo = false) {
    return queued(async () => {
      undoOffer = null;
      try {
        const last = redo ? explorerRedo : explorerEdit;
        if (last && last.file !== activeFile) {
          await switchFile(last.file);
          if (last.file !== activeFile) return;
        }
        await tick(); // the editor shows that file's own history
        const done = redo ? yamlEditor?.redo() : yamlEditor?.undo();
        if (!done) { message = redo ? "Nothing to redo" : "Nothing to undo"; return; }
        if (redo) { explorerRedo = null; explorerEdit = last; } else { explorerEdit = null; explorerRedo = last; }
        message = redo ? "Redone" : "Undone";
        clearTimeout(checkTimer); await recheck();
        const node = !redo && last?.key ? findNode(checked.outline, last.key) : null;
        if (node) await select(node, "none");
        await tick();
        outlineView?.focusSelection();
      } catch (error) { message = String(error); }
    });
  }

  async function openPath(target: string) {
    if (/\.jmx$/i.test(target)) return openJmx(target);
    if (!api || opening) return;
    opening = true;
    try {
      const opened = await api.open(target);
      plan = path = opened.path;
      activeFile = "";
      others = {};
      revision++; lastAgentEdit = null;
      text = savedText = checkedText = opened.text;
      clearProjectIndex();
      checked = { ...opened.checked, outline: reconcile([], opened.checked.outline) };
      lastShown = outlineMemory([], checked.outline);
      pendingLine = null;
      outlineText = opened.text;
      if (!isPreview) {
        const item = { path: opened.path, name: opened.checked.name?.trim() || opened.path.split(/[\\/]/).pop() || opened.path };
        recentPlans = [item, ...recentPlans.filter((previous) => previous.path !== item.path)].slice(0, 10);
        storeRecentPlans(recentPlans);
      }
      selected = null;
      flags = [];
      message = "";
      files = [];
      await refreshFiles();
    } catch (error) {
      message = String(error);
    } finally {
      opening = false;
    }
  }

  async function open() {
    const picked = await api?.pickPlan();
    if (picked) await openPath(picked);
  }

  /** Opens a JMeter test plan by converting it into a new plan folder beside it; the JMX is
   * not written. The report of what needs review shows once the plan is open. */
  async function openJmx(source: string) {
    if (!api || opening) return;
    opening = true;
    let converted: JmxImported;
    try {
      converted = await api.jmxImport(source);
    } catch (error) {
      message = String(error);
      return;
    } finally {
      opening = false;
    }
    await openPath(converted.path);
    if (plan === converted.path) {
      jmx = { ...converted, source };
      translations = {};
      jmxOpen = true;
    }
  }

  /** Scripts of the open JMX report an agent can translate: not yet done in this session. */
  function translatable(report: JmxImported["report"]) {
    return report.scripts.filter((s) => ["groovy", "beanshell", "javascript", "js"].includes(s.language) && translations[s.file]?.status !== "done");
  }

  /** Translates the report's scripts with the chosen agent, three at a time. Studio writes
   * each JavaScript file over its placeholder; the open script editor reloads it. */
  async function translateScripts() {
    if (!api || !jmx || !translator || translating) return;
    const plan = jmx.path;
    const queue = translatable(jmx.report);
    for (const script of queue) translations[script.file] = { status: "running" };
    const worker = async () => {
      for (let script = queue.shift(); script; script = queue.shift()) {
        try {
          const translated = await api!.translateScript(plan, script.file, script.language, translator);
          translations[script.file] = { status: "done", message: translated.file };
          window.dispatchEvent(new CustomEvent("bt-script-written", { detail: translated.file }));
        } catch (error) {
          translations[script.file] = { status: "failed", message: String(error) };
        }
      }
    };
    await Promise.all([worker(), worker(), worker()]);
    const results = Object.values(translations);
    const done = results.filter((t) => t.status === "done").length;
    const failed = results.filter((t) => t.status === "failed").length;
    message = failed ? `${done} script${done === 1 ? "" : "s"} translated, ${failed} failed` : `${done} script${done === 1 ? "" : "s"} translated; validate to check them`;
  }

  async function importJmx() {
    const picked = await api?.pickJmx();
    if (picked) await openJmx(picked);
  }

  /** Goes to the step a report note is about and closes the report. */
  function goToNote(note: ImportNote) {
    const node = noteTarget(checked.outline, note.path);
    if (!node) return;
    jmxOpen = false;
    select(node);
  }

  /** Saves one file; a file changed on disk since it was read is only replaced after asking. */
  async function saveFile(file: string, next: string): Promise<boolean> {
    const saved = await saveChecked(file, nameOf(file), next, { save: (f, t) => api!.save(f, t), read: (f) => api!.readFile(f), confirm: (q) => api!.confirm(q) });
    if (!saved) message = `Not saved: ${nameOf(file)} changed on disk. Your edits are still in the editor.`;
    return saved;
  }

  async function save() {
    if (!api || path === null) return false;
    try {
      for (const [file, other] of Object.entries(others)) {
        if (other.text === other.saved) continue;
        const next = other.text;
        if (!(await saveFile(file, next))) return false;
        other.saved = next;
      }
      const next = text;
      if (!(await saveFile(path, next))) return false;
      savedText = next;
      message = "Saved";
      void refreshFiles();
      return true;
    } catch (error) {
      message = String(error);
    }
  }

  /** Saves the file in the editor only; Save All (and a run) saves every changed file. */
  async function saveCurrent() {
    if (!api || path === null) return;
    try {
      const next = text;
      if (!(await saveFile(path, next))) return;
      savedText = next;
      message = `Saved ${fileName}`;
      void refreshFiles();
    } catch (error) { message = String(error); }
  }

  /** Back to the start screen. Unsaved changes are lost, after a question. */
  async function closeProject() {
    if (!api || plan === null) return;
    if (running) { message = "Stop the run before closing"; return; }
    if (dirty && !(await api.confirm("Close without saving your changes?"))) return;
    plan = path = null;
    activeFile = ""; others = {}; text = savedText = checkedText = outlineText = "";
    lastShown = []; pendingLine = null; clearProjectIndex();
    checked = { name: null, diagnostics: [], outline: [], tests: [] };
    selected = null; flags = []; flagSets = []; flagsOpen = false; searchOpen = false; jmx = null; jmxOpen = false; files = []; message = "";
  }

  // The application menu (and its shortcuts) run the same actions as the buttons.
  const runMenu = menuDispatcher({
    "new-project": newPlan, "new-single-file": newSingleFilePlan, "open-project": openFolder, "open-plan": open, "close-project": closeProject,
    "import-har": () => (importing = true), "import-jmx": importJmx, save: saveCurrent, "save-all": save,
    "find-replace": () => { if (path) searchOpen = true; }, palette: () => (palette = true),
    "toggle-mode": () => (view = view === "yaml" ? "ui" : "yaml"), "toggle-chat": () => (assistantOpen = !assistantOpen), "next-problem": nextProblem,
    "theme-system": () => (theme = "system"), "theme-light": () => (theme = "light"), "theme-dark": () => (theme = "dark"),
    validate: () => start(true), run: runPressed, stop, "csv-results": chooseCsv,
    "correlation-rules": () => (rulesOpen = true), "inline-scripts": inlineAllScripts, "jmx-report": () => { if (jmx) jmxOpen = true; },
    shortcuts: () => (help = true),
    "recent-clear": () => { recentPlans = []; storeRecentPlans(recentPlans); },
  });
  function menuAction(id: string) {
    const recent = recentTarget(id, recentPlans);
    if (recent) void openPath(recent);
    else runMenu(id, "menu");
  }
  $effect(() => {
    if (!isDesktop) return;
    void invoke("menu_recent", { items: recentPlans.map(({ name, path }) => ({ name, path })) }).catch(() => {});
  });
  $effect(() => {
    if (!isDesktop) return;
    void invoke("menu_state", { hasPlan: path !== null, running, hasJmx: !!jmx }).catch(() => {});
  });

  /** Run: there is no default test. With one test Run starts it; with more, it drops down the
   * list of tests to pick one. */
  function runPressed() {
    if (running) return;
    const tests = checked.tests.map(([id]) => id);
    if (tests.length === 1) void start(false, tests[0]);
    else if (tests.length) { if (runMenuOpen) closeRunMenu(); else runMenuOpen = true; }
    // A plan that cannot be read lists no tests: that is not a plan without tests.
    else message = runBlockedMessage(errors.length);
  }

  // The list of tests takes the keyboard while it is open: the first test has the focus,
  // arrows move, Enter starts the test, Escape closes the list and gives the focus back to Run.
  let runButton = $state<HTMLButtonElement>();
  let runMenuElement = $state<HTMLDivElement>();
  const runMenuItems = () => [...(runMenuElement?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? [])];
  $effect(() => { if (runMenuOpen && runMenuElement) runMenuItems()[0]?.focus(); });
  function closeRunMenu(focusRun = true) {
    runMenuOpen = false;
    if (focusRun) queueMicrotask(() => runButton?.focus());
  }
  function runMenuKey(event: KeyboardEvent) {
    const items = runMenuItems();
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeRunMenu(); return; }
    if (event.key === "Tab") { closeRunMenu(false); return; }
    if (event.key === "Enter" || event.key === " ") { event.preventDefault(); items[current]?.click(); return; }
    const next = menuMove(current, event.key, items.length);
    if (next !== null) { event.preventDefault(); items[next].focus(); }
  }

  /** Validate runs every flow once, in the validation window; a load run runs `test`. */
  let starting = false;
  async function start(validate: boolean, test: string | null = null) {
    runMenuOpen = false;
    if (validate) openValidation();
    if (!api || path === null || running || starting) return;
    if (!validate && !test) { runPressed(); return; }
    // Why nothing starts is said where the user is looking: in the validation window too.
    if (errors.length) {
      message = errorsNotice(errors.length);
      if (validate) { noticeOfErrors = true; dispatch({ type: "patch", fields: { notice: message } }); }
      return;
    }
    starting = true;
    try {
      if (dirty && !(await save())) { if (validate) dispatch({ type: "patch", fields: { notice: "The plan could not be saved" } }); return; } // the engine reads the file
      agentRun = false;
      runMode = validate ? "validate" : "run";
      running = true;
      stopping = false;
      engineInfo = "";
    } finally { starting = false; }
    if (validate) {
      eventQueue = [];
      dispatch({ type: "reset", phase: "Starting standalone engine…", agent: false });
    } else {
      workspace?.showResults();
      dockMode = "run";
      ticks = [];
      summary = null;
      logs = [];
      exitCode = undefined;
    }
    try {
      await api.start(plan!, validate ? null : test, validate, csv, validate ? onErrorPolicy(validation.options) : onError==="plan"?null:onError, validate && validation.options.thinkTime);
    } catch (error) {
      running = false;
      if (validate) {
        dispatch({ type: "events", events: [{ type: "log", line: String(error) }] });
        dispatch({ type: "exit", code: 1 });
      } else {
        logs = [String(error)];
        exitCode = 1;
      }
    }
  }

  async function stop() {
    try {
      if (agentRun && path) {
        await Promise.all(["codex", "claude"].map(agent => invoke("agent_stop", {path: plan, agent})));
        running = false;
        dispatch({ type: "patch", fields: { running: false, phase: "Validation stopped with chat" } });
      } else await api?.stop();
      stopping = true;
      if (validation.running) dispatch({ type: "patch", fields: { stopping: true } });
    }
    catch (error) {
      if (runMode === "validate") dispatch({ type: "events", events: [{ type: "log", line: String(error) }] });
      else logs.push(String(error));
    }
  }
  async function chooseCsv() {
    try { const picked = await api?.pickCsv(); if (picked) csv = picked; }
    catch (error) { message = String(error); }
  }

  /** A new project: a folder with a breaktest.config.ts and a first flow. A folder that already
   * is a project (a breaktest.config.ts, or an existing YAML project's breaktest.yaml) is opened
   * instead, as it is. */
  async function newPlan() {
    if (!api) return;
    if (dirty && !(await save())) return;
    try {
      const folder = await api.pickFolder();
      if (!folder) return;
      let manifest = "";
      for (const file of ["breaktest.config.ts", "breaktest.yaml"]) {
        try { await api.readFile(`${folder}/${file}`); manifest = `${folder}/${file}`; break; } catch { /* not there */ }
      }
      if (!manifest) {
        manifest = `${folder}/breaktest.config.ts`;
        await api.save(manifest, newTypeScriptProject(folder.split(/[\\/]/).pop() || "New test"));
      }
      await openPath(manifest);
    } catch (error) { message = String(error); }
  }

  /** A plan in one TypeScript file, without a project folder. */
  async function newSingleFilePlan() {
    if (!api) return;
    if (dirty && !(await save())) return;
    try {
      const target = await api.pickSavePlan("untitled.ts");
      if (!target) return;
      await api.save(target, newTypeScriptProject("New test"));
      await openPath(target);
    } catch (error) { message = String(error); }
  }

  async function openFolder() {
    const picked = await api?.pickFolder();
    if (picked) await openPath(picked);
  }

  /** A request, pause, transaction or parallel in a TypeScript flow: before or after a step, or
   * at the end of a container. A step that is no container takes it after itself. */
  function addTypeScript(target: OutlineNode, kind: string, placement: Placement) {
    return queued(async () => {
      try {
        await editIn(target.file ?? "", target);
        const added = addTypeScriptStep(text, checkedText!, target, kind, placement === "inside" && !tsContainer(target) ? "after" : placement);
        await showEdit(added.text, null, undefined, nodeKey(target));
        clearTimeout(checkTimer); await recheck();
        const created = nodeFrom(checked.outline, target.file ?? "", added.at, added.kind);
        if (created) await select(created, "scroll");
        message = `Added ${kind === "think" ? "pause" : kind}`;
      } catch (error) { message = String(error instanceof Error ? error.message : error); }
    });
  }

  async function add(target: OutlineNode | null, kind: string, placement: Placement) {
    if (target?.path[0] === "@ts") return addTypeScript(target, kind, placement);
    if (root && (kind === "flow" || kind === "fragment" || kind === "headers")) return addFile(kind);
    try {
      // Tests, profiles and a single-file plan's flows are written in the plan file, also when
      // they are added from a node in another file of the project.
      await editIn(insertFileOf(target, kind), target);
      const result = timed("insertNode", () => insertNode(text, planLevel(kind) ? null : target, kind, placement, checked.outline.find((n) => n.kind === "flow")?.detail));
      // A step shows in the tree at once; a test or profile once the check names it.
      const value = elements.find((e) => e.kind === kind)?.value as { name?: string } | undefined;
      const outline = target && !planLevel(kind) ? quickOutline(() => insertInOutline(checked.outline, { kind, label: value?.name ?? kind, detail: "" }, target, placement, result.path)) : null;
      await showEdit(result.text, outline, outline ? { file: target?.file, path: result.path } : undefined, target ? nodeKey(target) : "");
      if (!outline || view === "yaml") await selectPath(result.path);
      message = `Added ${kind}`;
    } catch (error) { message = String(error); }
  }

  /** The project's manifest as Studio holds it, for an edit of its `include` list. */
  function manifestState(): ManifestState {
    const manifest = plan!;
    return activeFile === ""
      ? { editor: { text, saved: savedText }, read: () => api!.readFile(manifest) }
      : { kept: others[manifest], read: () => api!.readFile(manifest) };
  }

  /** Stores an edit of the manifest: a manifest without unsaved changes is saved with it; one
   * with changes keeps them, and the edit, unsaved. */
  async function storeManifest(next: string, save: boolean) {
    if (!api || !plan) return;
    if (save) await api.save(plan, next);
    if (activeFile === "") { changed(next); if (save) savedText = next; }
    else if (others[plan]) others[plan] = { text: next, saved: save ? next : others[plan].saved };
  }

  /** In a project a new flow, shared transaction or shared header set is a new file in
   * flows/, shared/transactions/ or shared/headers/, which the manifest includes. */
  async function addFile(kind: string) {
    if (!api || !root) return;
    const { folder, stem, body } = newItemFile(kind);
    const taken = new Set([...checked.outline.map((n) => n.file), ...(function all(list: FileEntry[]): string[] { return list.flatMap((f) => [f.path, ...all(f.children)]); })(files)]);
    let id = stem, number = 1;
    while (taken.has(`${folder}/${id}.yaml`)) id = `${stem}${++number}`;
    try {
      // A file the manifest does not include is not read: the include edit is worked out
      // first, and when the manifest cannot take it the file is not written.
      await createIncluded(manifestState(), `${folder}/${id}.yaml`, () => api!.save(`${root}/${folder}/${id}.yaml`, body), storeManifest);
      clearTimeout(checkTimer); await recheck(); await refreshFiles();
      const node = checked.outline.find((n) => n.file === `${folder}/${id}.yaml`);
      if (node) await select(node);
      message = `Created ${folder}/${id}.yaml`;
    } catch (error) { message = String(error); }
  }

  /** Puts another file of the project in the editor; unsaved text of the current one is kept. */
  let switchSeq = 0;
  async function switchFile(file: string) {
    if (!api || file === activeFile || plan === null) return;
    const target = absOf(file);
    // Two switches at once (quick selections in different files): only the last one applies,
    // whichever read finishes first. Callers see that `activeFile` is not theirs.
    const seq = ++switchSeq;
    // Unsaved text is kept; a file without changes is read again, as it may have changed on disk.
    const kept = others[target] && others[target].text !== others[target].saved ? others[target] : undefined;
    const next = kept ? kept.text : await api.readFile(target);
    if (seq !== switchSeq) return;
    if (path) others[path] = { text, saved: savedText };
    delete others[target];
    path = target;
    activeFile = file;
    savedText = kept ? kept.saved : next;
    text = next;
    // The tree is of the texts the last check read, which need not be this one (its check may
    // have been dropped when the other file left the editor, or the file changed on disk): check
    // the plan again, and until then explorer edits wait for it (editIn).
    checkedText = outlineText = null;
    lastAgentEdit = null;
    revision++;
    checkRound++;
    clearTimeout(checkTimer);
    checkTimer = setTimeout(recheck, 0);
  }

  /** Before an explorer edit on `nodes` of `file`: that file in the editor, and the tree that of
   * its text. After another file came into the editor this waits for its check; the nodes must
   * then be unchanged by it (a check keeps unchanged nodes as the same objects). */
  async function editIn(file: string, ...nodes: (OutlineNode | null)[]) {
    if (file !== activeFile) await switchFile(file);
    if (file !== activeFile) throw new Error("Another file was opened meanwhile. Try again.");
    // Only a file that just came into the editor is waited for: after typing, the nodes the
    // explorer handed over may be at other places in the text.
    if (!outlineCurrent() && checkedText === null && outlineText === null) {
      for (let tries = 0; tries < 5 && !outlineCurrent(); tries++) { clearTimeout(checkTimer); await recheck(); }
      if (outlineCurrent() && nodes.some((node) => node && node.kind !== "file" && findNode(checked.outline, nodeKey(node)) !== node)) throw new Error("The outline changed. Select the item again.");
    }
    if (!outlineCurrent()) throw new Error("Wait for the outline to finish updating.");
  }

  /** The tree changed by an explorer edit, or null (then the check shows it). */
  function quickOutline(change: () => OutlineNode[]): OutlineNode[] | null {
    try { return timed("outline-edit", change); } catch { return null; }
  }

  function move(source: OutlineNode, target: OutlineNode, placement: Placement) {
    return queued(async () => {
      try {
        if ((source.file ?? "") !== (target.file ?? "")) throw new Error("Items move within their own file.");
        await editIn(source.file ?? "", source, target);
        if (source.path[0] === "@ts") {
          const moved = moveTypeScriptStep(text, checkedText!, source, target, placement);
          changed(moved.text);
          await recheck();
          // The step has another place in the tree now: the selection goes with it.
          const landed = nodeFrom(checked.outline, source.file ?? "", moved.at, source.kind);
          if (landed) await select(landed, "scroll");
          message = `Moved ${source.label}`; return;
        }
        const result = timed("moveNode", () => moveNode(text, source, target, placement));
        await showEdit(result.text, quickOutline(() => moveInOutline(checked.outline, source, target, placement, result.path)), { file: source.file, path: result.path }, nodeKey(source));
        message = `Moved ${source.label}`;
      } catch (error) { message = String(error); }
    });
  }

  /** The editor's text by file, as a check reads it: for what the store of recordings is compared with. */
  function currentBuffers(): Record<string, string> {
    const buffers: Record<string, string> = path === null ? {} : { [path]: text };
    for (const [file, other] of Object.entries(others)) if (other.text !== other.saved) buffers[file] = other.text;
    return buffers;
  }

  /** After something was removed: says when recordings are left that no request uses. */
  async function orphanNote(): Promise<string> {
    try {
      const count = (await api!.recordedStatus(plan!, currentBuffers())).orphaned.length;
      return count ? ` · ${count} recording${count === 1 ? " is" : "s are"} no longer used: "Remove orphaned recordings" deletes ${count === 1 ? "it" : "them"}` : "";
    } catch { return ""; }
  }

  /** Deletes the recordings no request names, after a question. */
  async function cleanRecordings() {
    if (!api || !plan) return;
    try {
      const status = await api.recordedStatus(plan, currentBuffers());
      if (status.planErrors) { message = "Fix the plan's errors before removing recordings"; return; }
      const count = status.orphaned.length;
      if (!count) { message = "No orphaned recordings"; return; }
      if (!(await api.confirm(`Delete ${count} recording${count === 1 ? "" : "s"} that no request uses? Undo in the editor does not bring a recording back.`))) return;
      message = `Removed ${(await api.recordedClean(plan, currentBuffers())).length} orphaned recording(s)`;
    } catch (error) { message = String(error); }
  }

  /** Copies a step in place; the copy's requests do not share the original's recordings. */
  function duplicateItem(node: OutlineNode) {
    return queued(async () => {
      try {
        await editIn(node.file ?? "", node);
        if (node.path[0] === "@ts") {
          const copied = node.kind === "profile" ? duplicateTypeScriptProfile(text, checkedText!, node) : duplicateTypeScriptStep(text, checkedText!, node);
          await showEdit(copied.text, null, undefined, nodeKey(node));
          clearTimeout(checkTimer); await recheck();
          const copy = nodeFrom(checked.outline, node.file ?? "", copied.at, node.kind);
          if (copy) await select(copy, "scroll");
          message = `Duplicated ${node.label}`; return;
        }
        const result = timed("duplicateNode", () => duplicateNode(text, node));
        const outline = quickOutline(() => duplicateInOutline(checked.outline, node, result.path));
        await showEdit(result.text, outline, outline ? { file: node.file, path: result.path } : undefined, nodeKey(node));
        if (!outline) { clearTimeout(checkTimer); await recheck(); }
        const copy = findNode(checked.outline, nodeKey({ file: node.file, path: result.path }));
        if (copy) await select(copy);
        message = `Duplicated ${node.label}`;
      } catch (error) { message = String(error); }
    });
  }

  function toggleNode(node: OutlineNode) {
    if (node.path[0] === "@ts") { message = TS_DISABLE; return Promise.resolve(); }
    return queued(async () => {
      try {
        await editIn(node.file ?? "", node);
        const next = timed("toggleEnabled", () => toggleEnabled(text, node));
        const outline = quickOutline(() => toggleInOutline(checked.outline, node));
        await showEdit(next, outline, outline ? node : undefined, nodeKey(node));
        if (!outline) { clearTimeout(checkTimer); await recheck(); }
        const updated = findNode(checked.outline, nodeKey(node));
        if (updated) await select(updated);
      } catch (error) { message = String(error); }
    });
  }

  /** Takes an item out of the plan. A file (a flow of a project, a data file) is deleted from
   * disk, after a question. */
  function removeItem(node: OutlineNode) {
    // In line with the other explorer edits: a move still on its way would otherwise work on
    // the paths of before this removal.
    return queued(() => removeNow(node));
  }
  async function removeNow(node: OutlineNode) {
    if (!api) return;
    try {
      if (node.kind === "file" || (node.file && !node.path.length)) {
        const target = absOf(node.file!);
        if (target === plan) throw new Error("The plan file itself cannot be deleted here.");
        if (!(await api.confirm(`Delete ${node.file}? This cannot be undone.`))) return;
        if (path === target) await switchFile("");
        delete others[target];
        await api.deleteFile(target);
        // An `include` entry that names just this file would name nothing: it goes too.
        const unlisted = root ? await uninclude(manifestState(), node.file!, storeManifest) : "none";
        selected = null;
        await refreshFiles(); clearTimeout(checkTimer); await recheck();
        const note = unlisted === "removed" ? "; removed from include" : unlisted === "none" ? "" : `; remove it from include in breaktest.yaml by hand (${unlisted})`;
        message = `Deleted ${node.file}${note}${await orphanNote()}`;
        return;
      }
      await editIn(node.file ?? "", node);
      if (node.path[0] === "@ts") {
        const removed = removeTypeScriptStep(text, checkedText!, node);
        await showEdit(removed.text, null, null, nodeKey(node));
        clearTimeout(checkTimer); await recheck();
        // The step that took its place, or the container, is selected.
        const near = nodeNear(checked.outline, node.file ?? "", removed.at);
        if (near) await select(near, "scroll");
        offerUndo(`Removed ${node.label}`, "");
        return;
      }
      const next = timed("removeNode", () => removeNode(text, node));
      const outline = quickOutline(() => removeFromOutline(checked.outline, node));
      await showEdit(next, outline, null, nodeKey(node));
      if (!outline) { clearTimeout(checkTimer); await recheck(); }
      offerUndo(`Removed ${node.label}`, await orphanNote());
    } catch (error) { message = String(error); }
  }

  /** Moves a transaction of a TypeScript flow into a function of its own. */
  function extractItem(node: OutlineNode) {
    return queued(async () => {
      try {
        await editIn(node.file ?? "", node);
        const extracted = extractTypeScriptTransaction(text, checkedText!, node);
        await showEdit(extracted.text, null, undefined, nodeKey(node));
        clearTimeout(checkTimer); await recheck();
        const call = nodeFrom(checked.outline, node.file ?? "", extracted.at, "call");
        if (call) await select(call, "scroll");
        message = `Extracted ${node.label} to a function`;
      } catch (error) { message = String(error instanceof Error ? error.message : error); }
    });
  }

  async function makeDefaultProfile(node: OutlineNode) {
    try {
      await editIn(node.file ?? "", node);
      if (node.path[0] === "@ts") {
        await queued(async () => {
          await showEdit(setDefaultTypeScriptProfile(text, checkedText!, node), null, undefined, nodeKey(node));
          clearTimeout(checkTimer); await recheck();
        });
        message = `${node.label} is the default profile`; return;
      }
      changed(setDefaultProfile(text, node.path[1])); clearTimeout(checkTimer); await recheck();
      message = `${node.label} is the default profile`;
    } catch (error) { message = String(error); }
  }

  /** Scrolls the YAML editor to `node`, once its line is known: an explorer edit's tree has the
   * lines of before the edit until its check returns. `focus` puts the cursor in the editor. */
  let pendingLine: { key: string; focus: boolean } | null = null;
  function revealNode(node: OutlineNode, focus = true) {
    if (checkedText === text) { pendingLine = null; queueMicrotask(() => yamlEditor?.goToLine(node.line, focus)); }
    else { pendingLine = { key: nodeKey(node), focus }; clearTimeout(checkTimer); checkTimer = setTimeout(recheck, 0); }
  }

  /** `reveal`: in YAML-mode scroll the editor to it, with the cursor (`"focus"`) or without
   * (`"scroll"`: stepping from a panel keeps the keyboard there), or not at all (`"none"`). */
  /** The latest selection: one that finishes after a later one (its file read slower) is dropped. */
  let selectSeq = 0;
  async function select(node: OutlineNode, reveal: "focus" | "scroll" | "none" = "focus") {
    if (node.kind === "folder" || node.kind === "sharedGroup") return;
    const seq = ++selectSeq;
    // A file opens as text, like in an IDE; the plan file itself is the plan.
    if (node.kind === "file") {
      if (Number(node.detail) > 2_000_000) { message = `${node.file} is too large to edit here`; return; }
      try { await switchFile(absOf(node.file!) === plan ? "" : node.file!); } catch (error) { message = String(error); return; }
      if (seq !== selectSeq) return;
      selected = node;
      return;
    }
    if ((node.file ?? "") !== activeFile) {
      try { await switchFile(node.file ?? ""); } catch (error) { message = String(error); return; }
      if (seq !== selectSeq || (node.file ?? "") !== activeFile) return;
    }
    selected = node;
    if (view === "yaml" && reveal !== "none") revealNode(node, reveal === "focus");
  }

  async function inlineAllScripts() {
    if(!api||!path)return;
    const snapshot=text,file=path,planFile=plan!;
    try {
      const next=await inlineScriptFiles(snapshot,ref=>api!.readScript(planFile,ref));
      if(text!==snapshot||path!==file)throw new Error("The plan changed while reading scripts. Try again.");
      changed(next);
    }catch(error){notes=[String(error)];}
  }

  async function navigateSample(sample:Sample) {
    if(!sample.sourcePath)return;
    if (sample.sourcePath[0] === "@ts") {
      try {
        const file = sample.sourcePath[1] === plan?.split(/[\\/]/).at(-1) ? "" : sample.sourcePath[1];
        if (file !== activeFile) await switchFile(file);
        const node = await locateTypeScriptCall(text, sample.sourcePath);
        if (!node) { message = "The source changed since this run; validate again."; return; }
        await select({ ...node, file });
      } catch (error) { message = String(error); }
      return;
    }
    let target=sample.sourcePath;
    let node=findNode(checked.outline,planKey(target));
    while(!node&&target.length){target=target.slice(0,-1);node=findNode(checked.outline,planKey(target));}
    if(node)void select(node);
  }

  /** An edit asked for by the results (an assertion or extractor from a response, or showing
   * a request's tab): the request's file comes into the editor and the edit goes in as a form
   * edit does, so undo works. */
  async function editRequest(edit: RequestEdit): Promise<RequestEditResult> {
    const target = edit.target;
    try {
      // The plan's files are found through the outline: it must be that of the text.
      for (let tries = 0; tries < 5 && !outlineCurrent(); tries++) { clearTimeout(checkTimer); await recheck(); }
      if (!outlineCurrent()) return { ok: false, message: "Wait for the outline to finish updating." };
      if ("sourcePath" in target && target.sourcePath[0] === "@ts") {
        const file = target.sourcePath[1] === plan?.split(/[\\/]/).at(-1) ? "" : target.sourcePath[1];
        if(file!==activeFile)await switchFile(file);
        const request=await locateTypeScriptCall(text,target.sourcePath);
        if(!request)return {ok:false,message:PLAN_CHANGED};
        if(edit.add){const result=addTypeScriptResponseRule(text,text,request,edit.add);changed(result.text);return {ok:true,message:result.message};}
        await select({...request,file}); view="ui";return {ok:true,message:"Selected request"};
      }
      const place = "sourcePath" in target ? planPlace(target.sourcePath) : { file: target.file, path: target.path };
      if (place.file !== activeFile) await switchFile(place.file);
      if (place.file !== activeFile) return { ok: false, message: PLAN_CHANGED };
      // In the file as it is now: the request the run sent, wherever it went, or nothing.
      const found = "sourcePath" in target ? locateRequest(text, place.path, target) : { ok: true as const, path: place.path };
      if (!found.ok) return found;
      let message = "";
      if (edit.add) {
        const done = applyAddition(text, found.path, edit.add);
        changed(done.text);
        message = done.message;
      }
      if (edit.show) {
        clearTimeout(checkTimer); await recheck();
        const node = findNode(checked.outline, nodeKey({ file: place.file || undefined, path: found.path }));
        if (!node) return { ok: false, message: PLAN_CHANGED };
        await select(node);
        view = "ui";
        showRequestTab(edit.show);
      }
      return { ok: true, message };
    } catch (error) { return { ok: false, message: error instanceof Error ? error.message : String(error) }; }
  }

  /** The file and the path in it of a place in the plan as the engine names it
   * (`flows.<id>.steps…`, `shared.transactions.<id>.steps…`): in a project, the item's own file. */
  function planPlace(target: string[]): { file: string; path: string[] } {
    const shared = target[0] === "shared";
    const [id, ...rest] = target.slice(shared ? 2 : 1);
    const owner = root && checked.outline.find((n) => n.file && ((target[0] === "flows" && n.kind === "flow" && n.detail === id) || (shared && target[1] === "transactions" && n.kind === "fragment" && n.label === id)));
    return owner ? { file: owner.file ?? "", path: rest } : { file: "", path: target };
  }
  /** The node key of a place in the plan as the engine names it. */
  function planKey(target: string[]): string {
    const place = planPlace(target);
    return nodeKey({ file: place.file || undefined, path: place.path });
  }

  /** Opens a file beside the plan in the editor, as picking it in the file tree does. */
  async function openFile(file: string) {
    await refreshFiles();
    const node = (function find(list: OutlineNode[]): OutlineNode | undefined { for (const n of list) { if (n.kind === "file" && n.file === file) return n; const inside = find(n.children); if (inside) return inside; } })(fileNodes(files));
    await select(node ?? { kind: "file", label: file.split("/").pop() ?? file, detail: "0", path: ["@file"], file, section: "files", line: 1, children: [] });
  }

  /** Selects the item at a path of the file in the editor once the outline has caught up. */
  async function selectPath(target: string[]) {
    // A check already on its way may answer for older text: check until the outline is current.
    for (let tries = 0; tries < 5 && checkedText !== text; tries++) { clearTimeout(checkTimer); await recheck(); }
    const node = findNode(checked.outline, nodeKey({ file: activeFile || undefined, path: target }));
    if (node) await select(node);
  }

  /** Every YAML file of the plan with its current text: the editor's, unsaved, or on disk. */
  async function planFiles(): Promise<PlanFile[]> {
    if (!api || plan === null) return [];
    const names = new Set<string>([""]);
    for (const node of checked.outline) if (node.file && node.kind !== "file" && /\.ya?ml$/i.test(node.file)) names.add(node.file);
    if (activeFile && /\.ya?ml$/i.test(activeFile)) names.add(activeFile);
    return Promise.all([...names].map(async (file) => ({ file, text: file === activeFile ? text : others[absOf(file)]?.text ?? await api!.readFile(absOf(file)) })));
  }
  /** Puts new text in files of the plan (Search / Replace): the editor's file as an edit, the
   * others as unsaved buffers, as when they were edited in the editor. */
  async function editFiles(changes: Record<string, string>) {
    for (const [file, next] of Object.entries(changes)) {
      if (file === activeFile) { changed(next); continue; }
      const abs = absOf(file);
      const saved = others[abs]?.saved ?? await api!.readFile(abs);
      others[abs] = { text: next, saved };
      flags = []; revision++; planEdits++;
    }
    clearTimeout(checkTimer); await recheck();
  }
  /** Shows a search match: its element selected, and in YAML-mode its line. The keyboard stays
   * in the search panel, so Enter goes on to the next match. */
  async function goToHit(hit: SearchHit, line: number) {
    const node = findNode(checked.outline, nodeKey({ file: hit.file || undefined, path: hit.owner.path }));
    // The match's line is that of the text searched, which is the text in the editor.
    if (node) await select(node, "none");
    else if (hit.file !== activeFile) { try { await switchFile(hit.file); } catch (error) { message = String(error); return; } }
    if (view === "yaml" || !node) { view = "yaml"; pendingLine = null; await tick(); yamlEditor?.goToLine(line, false); }
  }
  // The elements each pattern flag matches, again whenever the plan's outline changes.
  let flagRound = 0;
  $effect(() => {
    const sets = $state.snapshot(flagSets) as FlagSet[];
    const outline = tree;
    const round = ++flagRound;
    const timer = setTimeout(async () => {
      let found: PlanFile[] = [];
      if (sets.some((set) => set.mode === "fields" && set.query.trim())) { try { found = await planFiles(); } catch { found = []; } }
      if (round !== flagRound) return;
      const next: Record<number, { keys: string[]; error?: string }> = {};
      for (const set of sets) {
        try { next[set.id] = { keys: flagKeys(set, outline, found) }; }
        catch (error) { next[set.id] = { keys: [], error: error instanceof Error ? error.message.replace(/^Invalid regular expression: /, "") : String(error) }; }
      }
      flagResults = next;
    }, 120);
    return () => clearTimeout(timer);
  });
  const flagMarksByKey = $derived(flagMarks(tree, [
    ...flagSets.filter((set) => set.query.trim()).map((set) => ({ color: flagColor(set.color), keys: flagResults[set.id]?.keys ?? [] })),
    { color: "var(--accent)", keys: flags },
  ]));
  /** The kinds of element in the plan, for the flag panel: once per outline. */
  const flagKinds = $derived(flagsOpen ? elementKinds(checked.outline) : []);
  const flagCount = $derived(Object.values(flagMarksByKey).filter((mark) => mark.colors.length).length);
  function openFlags() {
    if (!flagSets.length) flagSets = [newFlag([])];
    flagsOpen = true;
  }
  /** Selects the next or previous flagged element in explorer order. */
  function stepToFlag(keys: string[], delta: 1 | -1) {
    const key = stepFlag(explorerOrder(tree), keys, selected ? nodeKey(selected) : null, delta);
    const node = key ? findNode(tree, key) : null;
    if (node) void select(node, "scroll");
  }

  async function nextProblem() {
    const all = checked.diagnostics;
    if (!all.length) return;
    // The next problem after the cursor's file, wrapping round.
    const first = all.find((d) => d.file === path) ?? all[0];
    const file = fileOf(first.file);
    if (file !== null && file !== activeFile) {
      try { await switchFile(file); } catch (error) { message = String(error); return; }
    }
    view = "yaml";
    queueMicrotask(() => yamlEditor?.goToLine(first.line));
  }

  const commands = $derived<Command[]>([
    { id: "ask-ai", title: "Open agent chat", run: () => (assistantOpen = true) },
    { id: "inline-scripts", title: "Store all JavaScript inline in YAML", run: inlineAllScripts },
    { id: "search-plan", title: "Search / Replace", hint: "text in every file of the plan", keys: `${mod}⇧F`, run: () => (searchOpen = true) },
    { id: "flag-plan", title: "Flag elements", hint: "highlight what matches a pattern in the plan explorer", run: openFlags },
    { id: "validate", title: "Validate", hint: "run every flow once and show each request", keys: `${mod}↵`, run: () => start(true) },
    ...(path ? [{ id: "validation-window", title: "Show validation window", hint: "the requests of the last validation, without starting one", run: openValidation }] : []),
    { id: "run", title: "Run", hint: "start the load of a test", keys: `${mod}R`, run: runPressed },
    { id: "stop", title: "Stop", keys: `${mod}.`, run: stop },
    { id: "save", title: "Save", hint: "the file in the editor", keys: `${mod}S`, run: saveCurrent },
    { id: "open", title: "Open plan…", keys: `${mod}O`, run: open },
    { id: "open-folder", title: "Open project folder…", hint: "a folder with breaktest.config.ts or breaktest.yaml", run: openFolder },
    { id: "new-project", title: "New project…", hint: "a folder with breaktest.config.ts", run: newPlan },
    { id: "new-single-file", title: "New single-file plan (.ts)…", run: newSingleFilePlan },
    { id: "import-har", title: "Import HAR…", hint: "create a plan from a recording", keys: `${mod}I`, run: () => (importing = true) },
    { id: "import-jmx", title: "Open JMeter plan (JMX)…", hint: "convert it to a plan beside the JMX", keys: `${mod}⇧I`, run: importJmx },
    { id: "correlation-rules", title: "Correlation rules…", hint: "built-in, your own and the project's", run: () => (rulesOpen = true) },
    ...(path ? [{ id: "recordings", title: "Recordings…", hint: "what was recorded per request, and what is left over", run: () => (recordingsOpen = true) }, { id: "clean-recordings", title: "Remove orphaned recordings", hint: "recordings no request uses", run: cleanRecordings }] : []),
    ...(path ? [{ id: "save-all", title: "Save all", keys: `${mod}⌥S`, run: async () => { await save(); } }, { id: "close-project", title: "Close project", run: closeProject }] : []),
    ...(jmx ? [{ id: "jmx-report", title: "Show JMX import report", hint: jmx.summary, run: () => (jmxOpen = true) }] : []),
    { id: "toggle", title: view === "yaml" ? "Switch to UI-mode" : "Switch to YAML-mode", keys: `${mod}E`, run: () => (view = view === "yaml" ? "ui" : "yaml") },
    { id: "help", title: "Keyboard shortcuts", keys: "?", run: () => (help = true) },
    { id: "theme-light", title: "Appearance: light", run: () => (theme = "light") },
    { id: "theme-dark", title: "Appearance: dark", run: () => (theme = "dark") },
    { id: "theme-system", title: "Appearance: follow the system", run: () => (theme = "system") },
    ...checked.tests.map(([id]) => ({ id: `test-${id}`, title: `Run test: ${id}`, run: () => start(false, id) })),
    ...flatten(checked.outline).map(({ node, trail }) => ({ id: `go-${nodeKey(node)}`, title: node.label, hint: `${node.kind}${trail ? ` · ${trail}` : ""}${node.file ? ` · ${node.file}` : ""} · line ${node.line}`, run: () => void select(node) })),
  ]);

  function keydown(event: KeyboardEvent) {
    // A key can come from something that is no element (the window, the document).
    const origin = event.target instanceof Element ? event.target : null;
    if (origin?.closest(".agent-chat")) return;
    const command = event.metaKey || event.ctrlKey;
    const typing = !!origin?.closest("input, select, textarea, .cm-editor, .dropdown");
    if (command) {
      // The same ids as the application menu, which shows these shortcuts.
      if (event.shiftKey && event.key.toLowerCase() === "f") { event.preventDefault(); runMenu("find-replace", "keyboard"); return; }
      if (event.shiftKey && event.key.toLowerCase() === "i") { event.preventDefault(); runMenu("import-jmx"); return; }
      if (event.altKey && event.code === "KeyS") { event.preventDefault(); runMenu("save-all"); return; }
      const actions: Record<string, string> = { s: "save", o: "open-plan", i: "import-har", k: "palette", p: "palette", e: "toggle-mode", r: "run", ".": "stop", Enter: "validate" };
      if (event.key.toLowerCase() === "t" && !event.shiftKey && !event.altKey) { if (typing) return; event.preventDefault(); if (selected && (canDisable(selected) || selected.path[0] === "@ts")) void toggleNode(selected); return; }
      const action = actions[event.key];
      if (action) {
        event.preventDefault();
        runMenu(action);
      }
    } else if (event.key === "?" && !typing) {
      help = true;
    } else if (event.key === "Escape") {
      // The floating validation panel hides when nothing else takes the key.
      const other = help || runMenuOpen || typing || palette || importing || rulesOpen || recordingsOpen || jmxOpen || notes.length > 0;
      help = false;
      if (runMenuOpen) closeRunMenu();
      if (!other && validationOpen && !validationDetached) closeValidation();
    }
  }

  onMount(async () => {
    api = await backend;
    ready = true;
    api.agents().then((found) => { agents = found; translator = found.includes("claude") ? "claude" : (found[0] ?? ""); }).catch(() => {});
    api.onEvent((event) => {
      if (event.type === "engine") engineInfo = `${event.path} · PID ${event.pid}`;
      else if (event.type === "diagnostic") {
        const line = `${event.name}: ${event.message}`;
        if (runMode === "validate") queueValidation({ type: "log", line }); else logs.push(line);
      }
      else if (runMode === "validate") queueValidation(event);
      else if (event.type === "tick") ticks.push(event);
      else if (event.type === "summary") summary = event;
    });
    api.onLog((line) => { if (runMode === "validate") queueValidation({ type: "log", line }); else logs.push(line); });
    api.onExit((code) => {
      running = false;
      if (runMode === "validate") { flushValidation(); dispatch({ type: "exit", code }); }
      else exitCode = code;
    });
    // The detached validation window: what it asks for, and that it was closed. One that is
    // still there from before this window loaded gets the state as it is now.
    void mainLink(wireCommand, () => reattach(NO_PICK)).then((link) => {
      validationLink = link;
      if (validationDetached) { host.open(); replicaLive = true; snapshots.request("", -1); }
    });
    const initial = await api.initialPath();
    if (initial && /\.har$/i.test(initial)) {
      importFrom = initial;
      importing = true;
    } else if (initial) await openPath(initial);
  });
</script>

<svelte:window onkeydown={keydown} onfocus={() => void refreshFiles()} />


<div class="app" class:has-plan={path !== null}>
  <header class="bar">
    <strong class="product">BreakTest Studio</strong>
    {#if path}
      <span class="plan">{checked.name ?? fileName}</span>{#if root}<span class="dim project" title={root}>project</span>{/if}
      <span class="dim file" title={fileName}>{checked.outline.find((n) => n.kind === "flow" && activeFile !== "" && (n.file ?? "") === activeFile)?.label ?? fileName}{dirty ? " •" : ""}</span>
    {/if}
    <span class="spacer"></span>
    {#if path}
      <button class:on={assistantOpen} onclick={() => assistantOpen = !assistantOpen}>Chat</button>
      <div class="modes" role="tablist">
        <button class:on={view === "ui"} onclick={() => (view = "ui")} role="tab" aria-selected={view === "ui"}>UI</button>
        <button class:on={view === "yaml"} onclick={() => (view = "yaml")} role="tab" aria-selected={view === "yaml"}>{isTypeScript(path ?? "") ? "TypeScript" : "YAML"}</button>
      </div>
      <div class="joined">
        <button onclick={() => start(true)} disabled={running} title="Runs every flow once and shows each request in the validation window">Validate <kbd>{mod}↵</kbd></button>
        <button class="joined-end" class:on={validationOpen && !validationDetached} aria-pressed={validationOpen && !validationDetached} onclick={toggleValidation} title={validationDetached ? "Bring the validation window to the front" : "Show or hide the validation window, without starting a validation"}>Results{#if validation.running}<span class="dim" aria-label="running"> ◌</span>{:else if validation.failed}<span class="bad" aria-label={`${validation.failed} failed`}> ✕ {validation.failed}</span>{:else if validation.run && validation.exitCode === 0}<span class="ok" aria-label="passed"> ✓</span>{/if}</button>
      </div>
      {#if running}
        <button onclick={stop} disabled={stopping}>{stopping ? "Finishing…" : "Stop"} <kbd>{mod}.</kbd></button>
      {:else}
        <div class="run-picker">
          <button class="primary" bind:this={runButton} onclick={runPressed} aria-haspopup={checked.tests.length > 1 ? "menu" : undefined} aria-expanded={checked.tests.length > 1 ? runMenuOpen : undefined} title={checked.tests.length === 1 ? `Run test ${checked.tests[0][0]}` : checked.tests.length ? "Choose the test to run" : "The plan has no test yet"}>Run{checked.tests.length > 1 ? " ▾" : ""} <kbd>{mod}R</kbd></button>
          {#if runMenuOpen}
            <!-- Clicking beside the list closes it; Escape does the same from the keyboard. -->
            <div class="menu-backdrop" role="presentation" onclick={() => closeRunMenu()}></div>
            <div class="run-menu" role="menu" aria-label="Test to run" tabindex="-1" bind:this={runMenuElement} onkeydown={runMenuKey}>
              {#each checked.tests as [id] (id)}<button role="menuitem" tabindex="-1" onclick={() => start(false, id)}>{id}<span class="dim">{checked.outline.find((n) => n.kind === "test" && n.label === id)?.detail ?? ""}</span></button>{/each}
            </div>
          {/if}
        </div>
      {/if}
    {/if}
    <button class="ghost theme" onclick={nextTheme} title="Appearance: {theme === "system" ? "follows the system" : theme}. Click to change.">{theme === "light" ? "☀" : theme === "dark" ? "☾" : "◐"}</button>
    <button class="ghost" onclick={() => (palette = true)} title="Command palette"><kbd>{mod}K</kbd></button>
  </header>

  {#if path}
    <div class="run-settings">
      <button onclick={inlineAllScripts} disabled={running || isTypeScript(path ?? "")} title="Embed all referenced JavaScript in this YAML plan">Inline all scripts</button>
      <button class:on={searchOpen} onclick={() => (searchOpen = !searchOpen)} title="Find and replace text in the plan ({mod}⇧F)">Search / Replace</button>
      <button class:on={flagsOpen} onclick={() => (flagsOpen ? (flagsOpen = false) : openFlags())} title="Highlight elements that match a pattern in the plan explorer">⚑ Flags{flagCount ? ` · ${flagCount}` : ""}</button>
      <span title={engineInfo || "Validate and Run launch the standalone bt process"}>{isPreview ? "Preview engine (simulated)" : engineInfo || "Standalone bt engine"}</span>
      <span class="spacer"></span>
      <label class="run-error">Run on error <Dropdown aria-label="On error during a load run" bind:value={onError} disabled={running} unset={onError === "plan"} title="What a user does after a failed request in a load run" options={[{ value: "plan", label: "as each flow says" }, { value: "continue", label: "continue" }, { value: "stop", label: "end the iteration" }, { value: "stopUser", label: "stop the user" }, { value: "stopTest", label: "stop the test" }]} /></label>
      {#if lastSummary?.csv?.error}<span class="bad" title={lastSummary.csv.error}>CSV incomplete: {lastSummary.csv.error}</span>{:else if lastSummary?.csv?.rows !== undefined}<span>{lastSummary.csv.rows} CSV rows saved</span>{/if}
      <button onclick={chooseCsv} disabled={running}>CSV results…</button>
      <span class="csv-path" title={csv ?? "CSV output is off"}>{csv ?? "Off"}</span>
      {#if csv}<button class="ghost" disabled={running} onclick={() => csv = null} aria-label="Disable CSV output">×</button>{/if}
    </div>
  {/if}
  {#if path === null}
    <main class="welcome">
      <Backdrop />
      <h1>BreakTest Studio</h1>
      <p class="dim">Open a plan to edit, validate and run it.</p>
      <div class="start">
        <button onclick={newPlan}>New project…</button>
        <button class="primary" onclick={open}>Open plan… <kbd>{mod}O</kbd></button>
        <button onclick={openFolder}>Open folder…</button>
        <button onclick={() => (importing = true)}>Import HAR… <kbd>{mod}I</kbd></button>
        <button onclick={importJmx} disabled={opening}>{opening ? "Converting…" : "Open JMX…"} <kbd>{mod}⇧I</kbd></button>
      </div>
      <section class="recent" aria-labelledby="recent-heading">
        <div class="recent-heading">
          <h2 id="recent-heading">Recently opened</h2>
          <span class="dim">{recentPlans.length ? `${recentPlans.length} of 10` : "Your plans appear here"}</span>
        </div>
        {#if recentPlans.length}
          <ul>
            {#each recentPlans as item (item.path)}
              <li>
                <button class="recent-open" onclick={() => openPath(item.path)} disabled={!ready || opening || isPreview} title={item.path}>
                  <span class="recent-icon" aria-hidden="true">▤</span>
                  <span class="recent-label"><strong>{item.name}</strong><span class="recent-path">{item.path}</span></span>
                  <span class="recent-arrow" aria-hidden="true">↗</span>
                </button>
                <button class="ghost recent-remove" onclick={() => forgetRecent(item.path)} aria-label={`Remove ${item.name} from recently opened`} title="Remove from list">×</button>
              </li>
            {/each}
          </ul>
        {:else}
          <p class="recent-empty dim">Open or create a test plan to pick up where you left off next time.</p>
        {/if}
      </section>
      {#if message}<p class="bad" role="alert">{message}</p>{/if}
    </main>
  {:else}
    <Workspace bind:this={workspace} showChat={assistantOpen}>
      {#snippet outline()}
        {#if flagsOpen}<FlagPanel bind:sets={flagSets} results={flagResults} selectedKey={selected ? nodeKey(selected) : null} kinds={flagKinds} manual={flags.length} onStep={stepToFlag} onClearManual={() => (flags = [])} onClose={() => (flagsOpen = false)} />{/if}
        {#key plan}<Outline bind:this={outlineView} onUndo={undoFromExplorer} nodes={tree} onRemove={removeItem} onDuplicate={duplicateItem} onExtract={extractItem} onDefaultProfile={makeDefaultProfile} selected={outlineSelected ?? (selected ? explorerKey(selected) : "")} onSelect={(node) => select(node, "scroll")} onMove={move} onAdd={add} onNew={newPlan} onToggleEnabled={toggleNode} remembered={lastShown} flags={flagMarksByKey} onToggleFlag={(node)=>{const key=nodeKey(node);flags=flags.includes(key)?flags.filter(f=>f!==key):[...flags,key];}} current={outlineCurrent()} />{/key}
        {#if checked.outline.length === 0}<p class="dim pad">The outline appears when the plan can be read.</p>{/if}
      {/snippet}
      {#snippet editor()}
        <div class="pane" class:hidden={!textView}>
          <Editor bind:this={yamlEditor} {text} file={path ?? ""} diagnostics={activeDiagnostics} onChange={(next) => { pendingLine = null; changed(next); }} project={editorProject} />
        </div>
        {#if !textView}<div class="pane">{#if isTypeScript(path ?? "")}<TypeScriptInspector node={selected && (selected.file ?? "") === activeFile ? selected : null} {text} onEdit={changed} api={api!} planPath={plan!} outline={checked.outline} validationSamples={validation.samples} validationStale={validation.stale} />{:else}<Inspector node={selected && (selected.file ?? "") === activeFile ? selected : null} {text} api={api!} planPath={plan!} onEdit={changed} outline={checked.outline} validationSamples={validation.samples} validationStale={validation.stale} planText={activeFile === "" ? text : others[plan!]?.text ?? ""} folder={base} files={(function all(list: FileEntry[]): string[] { return list.flatMap((f) => f.dir ? all(f.children) : [f.path]); })(files)} onOpenFile={(file) => void openFile(file)} onSelectPath={(target) => void selectPath(target)} onFilesChanged={() => void refreshFiles()} />{/if}</div>{/if}
      {/snippet}
      {#snippet chat()}<Assistant path={plan!} preview={!isDesktop} sync={syncAgent} onClose={()=>assistantOpen=false} onUndo={lastAgentEdit?.after===text ? ()=>{changed(lastAgentEdit!.before);lastAgentEdit=null;} : undefined} />{/snippet}
      {#snippet results()}<Results {api} {plan} onNavigate={navigateSample} onRequestEdit={editRequest} mode={dockMode} pending={NONE} phase="" running={running && runMode === "run"} samples={NONE} {ticks} {summary} {logs} {exitCode} />{/snippet}
    </Workspace>
    <footer class="status">
      <button class="ghost" onclick={nextProblem} disabled={checked.diagnostics.length === 0}>
        {#if errors.length}<span class="bad">✕ {errors.length}</span>{/if}
        {#if warnings.length}<span class="warn">▲ {warnings.length}</span>{/if}
        {#if checked.diagnostics.length === 0}<span class="ok">✓ No problems</span>{:else}<span class="first">{checked.diagnostics[0].message}</span>{/if}
      </button>
      <span class="spacer"></span>
      {#if message}<span class="dim">{#if undoOffer?.message === message}{undoOffer.head}{" — "}<button class="ghost undo" onclick={() => void undoFromExplorer()}>Undo</button>{message.slice(undoOffer.head.length)}{:else}{message}{/if}</span>{/if}
      {#if isPreview}<span class="warn">Browser preview: stand-in data</span>{/if}
      <button class="ghost" onclick={() => (help = true)}>Shortcuts <kbd>?</kbd></button>
    </footer>
  {/if}
</div>

{#if searchOpen && path}<PlanSearch nodes={checked.outline} {selected} {activeFile} project={!!root} {revision} loadFiles={planFiles} onEditFiles={editFiles} onGo={goToHit} onClose={() => (searchOpen = false)} />{/if}

{#if validationOpen && !validationDetached && path}
  <ValidationPanel onClose={closeValidation}>
    <ValidationView bind:this={validationView} state={validation} api={api ?? null} send={handleCommand} initialPick={pickIn(validation, validationPick)} onRequestEdit={editFromPanel}>
      {#snippet controls()}
        <span title={canDetach ? "Move the validation into a window of its own" : "A window of its own needs the desktop app: the browser preview has only this panel"}><button onclick={detach} disabled={!canDetach}>Detach</button></span>
        <button class="ghost" onclick={closeValidation} aria-label="Hide the validation window" title="Hide (Esc). A validation goes on; Results in the top bar shows it again.">×</button>
      {/snippet}
    </ValidationView>
  </ValidationPanel>
{/if}

{#if palette}<Palette {commands} onClose={() => (palette = false)} />{/if}

{#if importing && ready && api}
  <HarWizard
    {api}
    initial={importFrom}
    project={root ? plan : null}
    flows={checked.outline.filter((n) => n.kind === "flow").map((n) => n.detail)}
    beforeImport={async () => !dirty || !!(await save())}
    onClose={() => ((importing = false), (importFrom = null))}
    onImported={async (imported, importNotes) => {
      importing = false;
      importFrom = null;
      // A new flow of the open project (flows/<id>.yaml, or a TypeScript module the
      // configuration imports): read the project again and show the flow.
      const file = root ? fileOf(imported) : null;
      if (file && plan) {
        await openPath(plan);
        const node = checked.outline.find((n) => n.file === file && n.kind === "flow") ?? checked.outline.find((n) => n.file === file);
        if (node) await select(node);
      } else await openPath(imported);
      notes = importNotes;
    }}
  />
{/if}

{#if recordingsOpen && api && plan}<Recordings {api} {plan} buffers={currentBuffers} {text} fileName={activeFile || plan.replace(/^.*[\\/]/, "")} onEdit={changed} onClose={() => (recordingsOpen = false)} />{/if}
{#if rulesOpen && ready && api}<CorrelationRules {api} project={root} onClose={() => (rulesOpen = false)} />{/if}

{#if jmx && jmxOpen}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (jmxOpen = false)}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="sheet jmx-report" role="dialog" tabindex="-1" aria-labelledby="jmx-report-title" onclick={(event) => event.stopPropagation()}>
      <h3 id="jmx-report-title">Opened {jmx.source.split(/[\\/]/).pop()}</h3>
      <p class="dim">Converted to <code>{jmx.path}</code>. The JMX is not changed; Save writes this plan.</p>
      <p>{jmx.summary}</p>
      {#if jmx.report.correlations?.length}
        <details>
          <summary><strong>Correlated from the recording</strong> <span class="dim">({jmx.report.correlations.length})</span></summary>
          <ul>{#each jmx.report.correlations as line (line)}<li class="dim">{line}</li>{/each}</ul>
        </details>
      {/if}
      {#each [["Needs review", jmx.report.review], ["Not converted", jmx.report.unsupported]] as [title, list] (title)}
        {#if (list as ImportNote[]).length}
          <h4>{title} ({(list as ImportNote[]).length})</h4>
          {#each groupNotes(list as ImportNote[]) as group (group.element + group.reason)}
            <details open={groupNotes(list as ImportNote[]).length <= 3}>
              <summary><strong>{group.element}</strong> · {group.reason} <span class="dim">({group.notes.length})</span></summary>
              <ul class="jmx-notes">
                {#each group.notes as note, i (i)}
                  {@const target = noteTarget(checked.outline, note.path)}
                  <li>
                    {#if target}<button class="link" onclick={() => goToNote(note)} title="Go to this step">{note.path}</button>
                    {:else}<span class="dim">{note.path}</span>{/if}
                  </li>
                {/each}
              </ul>
            </details>
          {/each}
        {/if}
      {/each}
      {#if jmx.report.scripts.length}
        <h4>Scripts ({jmx.report.scripts.length})</h4>
        <p class="dim">Scripts are saved beside the plan under <code>scripts/</code>; each has a placeholder that fails until it is translated.</p>
        <ul class="jmx-notes jmx-scripts">
          {#each jmx.report.scripts as script (script.file)}
            {@const t = translations[script.file]}
            <li>
              <span class="script-state" class:bad={t?.status === "failed"} class:ok={t?.status === "done"}>{t?.status === "running" ? "◌" : t?.status === "done" ? "✓" : t?.status === "failed" ? "!" : "·"}</span>
              <code>{script.file.replace(/^scripts\//, "")}</code>
              <span class="dim">{script.language}, {script.lines} line{script.lines === 1 ? "" : "s"}{script.uses > 1 ? `, used ${script.uses}×` : ""}</span>
              {#if t?.status === "done"}<span class="dim">→ {t.message}</span>{:else if t?.status === "failed"}<span class="bad">{t.message}</span>{/if}
            </li>
          {/each}
        </ul>
        {#if agents.length && translatable(jmx.report).length}
          <div class="translate-row">
            {#if agents.length > 1}
              <Dropdown aria-label="Agent to translate with" bind:value={translator} disabled={translating} options={agents.map((agent) => ({ value: agent, label: agent === "codex" ? "Codex" : "Claude Code" }))} />
            {/if}
            <button onclick={translateScripts} disabled={translating || !translator}>
              {translating ? "Translating…" : `Translate ${translatable(jmx.report).length} script${translatable(jmx.report).length === 1 ? "" : "s"} to JavaScript${agents.length === 1 ? ` with ${translator === "codex" ? "Codex" : "Claude Code"}` : ""}`}
            </button>
            <span class="dim">One request per script, without tools. Each JavaScript file replaces its placeholder; review the result, then validate.</span>
          </div>
        {:else if !agents.length}
          <p class="dim">Install Claude Code or Codex to translate these scripts here.</p>
        {/if}
      {/if}
      <div class="sheet-actions"><button class="primary" onclick={() => (jmxOpen = false)}>OK</button></div>
    </div>
  </div>
{/if}

{#if notes.length}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (notes = [])}>
    <div class="sheet">
      <h3>Import finished</h3>
      <ul class="notes">
        {#each notes as note}<li>{note}</li>{/each}
      </ul>
      <button class="primary" onclick={() => (notes = [])}>OK</button>
    </div>
  </div>
{/if}

{#if help}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (help = false)}>
    <div class="sheet">
      <h3>Keyboard shortcuts</h3>
      <dl>
        {#each [["Command palette, go to any step", `${mod}K`], ["Validate", `${mod}↵`], ["Run", `${mod}R`], ["Stop", `${mod}.`], ["Enable or disable selected element", `${mod}T`], ["Switch UI / YAML", `${mod}E`], ["Save", `${mod}S`], ["Save all", `${mod}⌥S`], ["Open plan", `${mod}O`], ["Import HAR", `${mod}I`], ["Open JMX", `${mod}⇧I`], ["Find in YAML", `${mod}F`], ["This list", "?"]] as [what, keys]}
          <dt>{what}</dt>
          <dd><kbd>{keys}</kbd></dd>
        {/each}
      </dl>
    </div>
  </div>
{/if}

<style>
  .app {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: 44px minmax(0, 1fr) 26px;
  }

  .app.has-plan { grid-template-rows: 44px 34px minmax(0, 1fr) 26px; }
  .run-settings { display: flex; align-items: center; gap: 8px; padding: 0 12px; border-bottom: 1px solid var(--line); font-size: 11px; min-width: 0; }
  .run-settings > span:first-child, .csv-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; max-width: 40%; }
  .run-settings button, .run-settings :global(.dropdown) { font-size: 11px; padding: 2px 6px; }
  .run-settings button.on { background: var(--select); border-color: var(--accent); }
  .run-error { display: flex; align-items: center; gap: 6px; color: var(--dim); }
  .joined { display: flex; }
  .run-picker { position: relative; }
  .run-picker .menu-backdrop { position: fixed; inset: 0; z-index: 199; background: transparent; }
  .run-menu { position: absolute; right: 0; top: calc(100% + 4px); z-index: 200; display: flex; flex-direction: column; min-width: 200px; padding: 4px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; box-shadow: 0 8px 30px #0006; }
  .run-menu button { justify-content: space-between; gap: 16px; border: 0; padding: 6px 10px; }
  .run-menu .dim { color: var(--dim); font-size: 11px; }
  .joined button { border-radius: 6px 0 0 6px; }
  .joined button.joined-end { border-radius: 0 6px 6px 0; border-left: 0; }
  .joined button.on { background: var(--select); }
  .joined :global(.dropdown.joined-end) { border-radius: 0 6px 6px 0; border-left: 0; background: var(--raised); font-size: 12px; padding-top: 4px; padding-bottom: 4px; }

  .bar {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }

  .theme {
    font-size: 15px;
    padding: 2px 6px;
  }

  .product {
    letter-spacing: 0.01em;
  }

  .plan {
    margin-left: 10px;
    font-weight: 600;
  }

  .file {
    font-size: 12px;
  }

  .spacer {
    flex: 1;
  }

  .modes {
    display: flex;
    border: 1px solid var(--line);
    border-radius: 6px;
    overflow: hidden;
  }

  .modes button {
    border: none;
    border-radius: 0;
    background: transparent;
    padding: 4px 12px;
  }

  .modes button.on {
    background: var(--select);
    font-weight: 600;
  }

  .welcome {
    position: relative;
    grid-column: 1 / -1;
    grid-row: 2 / -1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: safe center;
    gap: 10px;
    padding: 32px 20px;
    overflow-y: auto;
  }

  .start {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
  }

  .recent { width: min(640px, 100%); margin-top: 24px; flex-shrink: 0; }
  .recent-heading { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; margin-bottom: 10px; }
  .recent-heading h2 { margin: 0; font-size: 14px; font-weight: 600; }
  .recent-heading > span { font-size: 12px; }
  .recent ul { list-style: none; padding: 4px; margin: 0; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); max-height: min(440px, max(170px, 100vh - 520px)); overflow-y: auto; }
  .recent li { display: flex; align-items: center; border-radius: 8px; }
  .recent li:hover, .recent li:focus-within { background: var(--raised); }
  .recent-open { display: flex; align-items: center; gap: 12px; flex: 1; min-width: 0; text-align: left; border: 0; background: transparent; padding: 10px 12px; }
  .recent-label { display: flex; flex-direction: column; gap: 3px; min-width: 0; flex: 1; }
  .recent-label strong { font-size: 13px; font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .recent-path { font-size: 11px; color: var(--dim); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .recent-icon { color: var(--accent); font-size: 20px; }
  .recent-arrow { color: var(--dim); }
  .recent-remove { margin-right: 6px; color: var(--dim); }
  .recent-empty { margin: 0; padding: 20px; border: 1px dashed var(--line); border-radius: 12px; font-size: 13px; }


  .notes {
    margin: 0 0 14px;
    padding-left: 18px;
    max-width: 520px;
    user-select: text;
  }

  .welcome h1 {
    margin: 0;
    font-size: 26px;
  }

  /* The start screen's text and buttons stand above its backdrop. */
  .welcome > :global(:not(.backdrop)) {
    position: relative;
    z-index: 1;
  }

  .pane {
    position: absolute;
    inset: 0;
    background: var(--panel);
  }

  .pane.hidden {
    visibility: hidden;
  }

  .status {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 8px;
    border-top: 1px solid var(--line);
    background: var(--panel);
    font-size: 12px;
  }

  .status button {
    padding: 0 6px;
    font-size: 12px;
  }

  .first {
    max-width: 60vw;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pad {
    padding: 10px 12px;
  }

  .ok {
    color: var(--ok);
  }

  .warn {
    color: var(--warn);
  }

  .bad {
    color: var(--bad);
  }

  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.35);
    display: grid;
    place-items: center;
    z-index: 10;
  }

  .sheet {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 16px 20px;
    min-width: 340px;
  }

  .sheet h3 {
    margin: 0 0 10px;
  }

  .jmx-report { width: min(760px, calc(100vw - 48px)); max-height: calc(100vh - 80px); overflow-y: auto; user-select: text; }
  .jmx-report h4 { margin: 16px 0 6px; font-size: 13px; }
  .jmx-report p { margin: 0 0 8px; }
  .jmx-report code { overflow-wrap: anywhere; }
  .jmx-report details { margin: 0 0 6px; }
  .jmx-report summary { cursor: pointer; font-size: 13px; }
  .jmx-notes { list-style: none; margin: 4px 0 8px; padding-left: 16px; font-size: 12px; }
  .jmx-scripts li { display: flex; flex-wrap: wrap; gap: 6px; align-items: baseline; padding: 2px 0; }
  .script-state { width: 12px; text-align: center; }
  .script-state.ok { color: var(--good, var(--accent)); }
  .jmx-scripts .bad, .script-state.bad { color: var(--bad); }
  .translate-row { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin: 8px 0; }
  .translate-row .dim { font-size: 11px; flex-basis: 100%; }
  .jmx-notes li { padding: 1px 0; }
  .jmx-report .link { background: none; border: none; padding: 0; color: var(--accent); cursor: pointer; text-align: left; font: inherit; }
  .jmx-report .link:hover { text-decoration: underline; }
  .sheet-actions { display: flex; justify-content: flex-end; margin-top: 12px; }

  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 6px 24px;
    margin: 0;
  }

  dd {
    margin: 0;
    text-align: right;
  }
</style>
