<script lang="ts">
  import MonitoringSetup from "./lib/MonitoringSetup.svelte";
  import RunStartup from "./lib/RunStartup.svelte";
  import LoadGenerators from "./lib/LoadGenerators.svelte";
  import { GeneratorSession } from "./lib/generators.svelte";
  import { SvelteMap } from "svelte/reactivity";
  import { actionCall, actionLocation } from "./lib/action-source";
  import { isFindShortcut, openLocalFind } from "./lib/local-find";
  import { sharedCrosshair, setSharedCrosshair } from "./lib/chart-crosshair";
  import { DEFAULT_CA_DAYS, loadRecorderSettings, saveRecorderSettings } from "./lib/recorder-settings";
  import licenseText from "../../../LICENSE?raw";
  import helpLinks from "./lib/help-links.json";
  import catalog from "./lib/agents.json";
  import TraceparentDialog from "./lib/TraceparentDialog.svelte";
  import SaveConflictDialog from "./lib/SaveConflict.svelte";
  import ConfirmDialog from "./lib/ConfirmDialog.svelte";
  import { appConfirmation, deleteEntriesQuestion, unusedRecordingsQuestion } from "./lib/confirm";
  import { onDestroy, onMount, setContext, tick, untrack } from "svelte";
  import { timed, measure } from "./lib/perf";
  import { reconcile, outlineMemory } from "./lib/outline-edit";
  import { standaloneMetricClock, compactLiveTicks, dashboardRequests, LiveScatter } from "./lib/live-chart";
  import { rawSamples, type RawSamples } from "./lib/raw-samples";
  import { nextFrame } from "./lib/next-frame";
  import { ScatterLoader, type ScatterState } from "./lib/scatter-load";
  import { backend, isPreview, isDesktop, nodeKey, fileNodes, headOf, readHead, type FileHead, type FileEntry, type Backend, type ImportUpdate, type Checked, type Diagnostic, type EngineEvent, type ImportNote, type ManualNote, type OutlineNode, type Sample, type Summary, type Tick } from "./lib/backend";
  import { noteTarget } from "./lib/jmx-report";
  import { importJmxFile, errorText, type JmxImportState } from "./lib/jmx-import";
  import { nameError, renamedPath } from "./lib/file-actions";
  import { applyTranslation, findMarkers, scriptOfNote, translationJob, type Marker } from "./lib/script-translate";
  import { newSingleFileProject } from "./lib/new-project";
  import { starterLeftovers } from "./lib/starter-leftovers";
  import { isMatchKind, matchLabels } from "./lib/stream-steps";
  import { canInsert, canRemove, tsContainer, type Placement } from "./lib/outline-rules";
  import Recordings from "./lib/Recordings.svelte";
  import BrowserSupport from "./lib/BrowserSupport.svelte";
  import CloseStudio from "./lib/CloseStudio.svelte";
  import UpdateDialog from "./lib/UpdateDialog.svelte";
  import { CHECK_EVERY_MS, FIRST_CHECK_MS, automatic as autoUpdate, blocker as updateBlocker, checkMessage, dueOnFocus, footerLabel, headline as updateHeadline, initial as updateInitial, offerOnce, reduce as reduceUpdate, setAutomatic as setAutoUpdate, unsavedNote, type UpdateAction } from "./lib/update";
  import { headedNote, idle as supportIdle, need as supportNeed, offersChromium, reduce as reduceSupport, usesBrowser, validationBrowser, type Choice, type Pending, type SupportEvent } from "./lib/browser-support";
  import { addFunctionCall } from "./lib/function-call";
  import { foldable, folderKey, folderOf, projectFolders, testFolders, testOptions, withinFolder, type EmptyFolder, type FolderSection } from "./lib/folders";
  import { createdIn, deleteFolder, flowDirectory, folderName, moveToFolder, renameFolder } from "./lib/folder-edit";
  import { functionsFile, moveFunctionFile, nextEntityName, createEntity, UnresolvedCollectionName, deleteEntity, renameProfile, renameTest, duplicateEntity, planFlowDeletion, prepareModuleRemoval, type Entity, type Patch } from "./lib/project-entities";
  import { sourceRevision, typescriptOutline } from "./lib/typescript-plan";
  import type { TypeScriptNode } from "./lib/typescript-plan";
  import ProjectSearch from "./lib/ProjectSearch.svelte";
  import { indexSource, search, type Match } from "./lib/project-search";
  import FlagPanel from "./lib/FlagPanel.svelte";
  import { flagKeys, flagMarks, newFlag, stepFlag, explorerOrder, matchesRecording, pattern, isRecordedField, type FlagRecording, type FlagSet } from "./lib/plan-flags";
  import Workspace from "./lib/Workspace.svelte";
  import { chatFocus, evidenceTarget } from "./lib/chat-ux";
  import ChatHost from "./lib/ChatHost.svelte";
  import ElementAgent from "./lib/ElementAgent.svelte";
  import { askShortcut, elementReference, inspectorField } from "./lib/element-agent";
  import EditorToolbar from "./lib/EditorToolbar.svelte";
  import { visit as visitEditor, type Navigation } from "./lib/editor-navigation";
  import ChatDock from "./lib/ChatDock.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { BridgeTexts, RESEND } from "./lib/bridge-texts";
  let assistant = $state<ChatHost>();
  let chatDock = $state<ReturnType<typeof ChatDock>>();
  let revision = $state(0);
  let agentRun = $state(false);
  import { listen } from "@tauri-apps/api/event";
  import type { ChatState } from "./lib/agent-chat";
  import { conflictQuestion, diskChanges, newConflicts, afterSave, saveChecked, syncPoint, withEndingsOf, type Buffer, type SaveConflict, type SaveDecision } from "./lib/disk-sync";
  import { sameText } from "./lib/text-change";
  import { getIn } from "./lib/form-value";
  import { plannedPeaks } from "./lib/load-model";
  import { runCommand } from "./lib/run-command";
  import { readRunSetups, rememberRunSetup, type RunSetup } from "./lib/run-setup";
  import RunHistory from "./lib/RunHistory.svelte";
  import { monotonic, restoreCharts, RunFeed, type AttachedRun } from "./lib/run-attach";
  import Editor from "./lib/Editor.svelte";
  import Outline from "./lib/Outline.svelte";
  import { applyForm, formModel } from "./lib/typescript-forms";
  import { addBrowserBlock, blockPattern, flowBlockSettings, validationProfile } from "./lib/browser-block";
  import { addProfileFile, freeName } from "./lib/profile-edit";
  import ExtractorReview from "./lib/ExtractorReview.svelte";
  import type { TextRange } from "./lib/literal-use";
  import TypeScriptInspector from "./lib/TypeScriptInspector.svelte";
  import { rewriteSettingsKey, type ProjectRewriteSettings } from "./lib/sampler-rewrite";
  import { isTypeScript, typeScriptProjectName, toggleTypeScriptStep, moveTypeScriptStep, removeTypeScriptStep, duplicateTypeScriptStep, addTypeScriptStep, setDefaultTypeScriptProfile, duplicateTypeScriptProfile, extractTypeScriptTransaction, nodeFrom, nodeNear, insertSamplerRewrite, insertBrowserAllowance, locateTypeScriptCall, addTypeScriptResponseRule } from "./lib/typescript-plan";
  import Results from "./lib/Results.svelte";
  import DeliveryStatus from "./lib/DeliveryStatus.svelte";
  import { deliveryStatus } from "./lib/delivery.ts";
  import ValidationPanel from "./lib/ValidationPanel.svelte";
  import { ValidationDiffs } from "./lib/validation-diffs";
  import ValidationView from "./lib/ValidationView.svelte";
  import { eventLogLines, logLevel, timestampLog } from "./lib/run-log";
  import { exportBlocked, exportEvents } from "./lib/validation-export";
  import { chatScreenshot, browserMissing, chatLoadRun, chatRun, chatStop, opensRuns, openTarget, saveHttp, unknownKind, type AgentAction, type ChatRun } from "./lib/agent-actions";
  import { analysisPrompt, dashboardDigest, liveRows, until, viewHint, type ChatView, type DashboardShown, type ResultsBrief, type TimeRange } from "./lib/chat-view";
  import { choiceArguments, readChoice } from "./lib/chat-model";
  import { flowAt, flowOfNode, preselect, sourceOffset, type TargetPick } from "./lib/validation-preselect";
  import { runSearch, type SearchProgress, type SearchQuery } from "./lib/validation-search";
  import { MAX_LOG_LINES, validationProfiles, applyAction, bridgePageStats, bridgeSamples, emptyValidation, errorsNotice, planChangedSince, Host, isCommand, lightState, NO_PICK, onErrorPolicy, pickAfter, pickIn, Publisher, readOptions, runOptions, SnapshotGate, storeOptions, viewportArgument, networkArgument, windowTitle, type Action, type PickRef, type ValidationCommand, type LogEvent, type ValidationItem, type ValidationState } from "./lib/validation-state";
  import { canDetach, closeValidationWindow, focusMainWindow, mainLink, openValidationWindow, type Link, type MainMessage } from "./lib/validation-link";
  import Dropdown from "./lib/Dropdown.svelte";
  import Palette, { type Command } from "./lib/Palette.svelte";
  import ImportProgress from "./lib/ImportProgress.svelte";
  import HarWizard from "./lib/HarWizard.svelte";
  import { reportPrompt, k6Prompt, type K6Import, type ReportImport } from "./lib/import-chat";
  import ImportReport from "./lib/ImportReport.svelte";
  import CorrelationRules from "./lib/CorrelationRules.svelte";
  import ExportPack from "./lib/ExportPack.svelte";
  import ExportSingleFile from "./lib/ExportSingleFile.svelte";
  import OpenPack from "./lib/OpenPack.svelte";
  import SaveAs from "./lib/SaveAs.svelte";
  import { carryProjectSettings, isProjectPlan, savedAsNotes, sizeLabel, unsavedBuffers, type ProjectSavedAs } from "./lib/save-as";
  import { droppedPack, isPack, unpackNotes } from "./lib/pack-open.ts";
  import { menuDispatcher, recentTarget } from "./lib/app-menu";
  import Backdrop from "./lib/Backdrop.svelte";
  import Problems from "./lib/Problems.svelte";
  import { extractorReports, type ExtractorReports } from "./lib/extractor-timing";
  import { problemKey, readIgnoredProblems, storeIgnoredProblems } from "./lib/problems";
  import { projectLabel, readRecentPlans, storeRecentPlans, type RecentPlan } from "./lib/recent-plans";
  import type { EditorProject } from "./lib/ts-editor";
  import { PLAN_CHANGED, type RequestEdit, type RequestEditResult } from "./lib/response-actions";
  import { showRequestTab } from "./lib/inspector-tab";

  let recentPlans = $state<RecentPlan[]>(readRecentPlans());
  let opening = $state(false);
  function forgetRecent(target: string) {
    recentPlans = recentPlans.filter((item) => item.path !== target);
    storeRecentPlans(recentPlans);
  }

  async function refreshRecentNames(transport: Backend) {
    const names = await Promise.all(recentPlans.map(async ({ path, name }) => {
      const source = await transport.readFile(path, false).catch(() => null);
      const title = source && typeScriptProjectName(source, path);
      return [path, { previous: name, title }] as const;
    }));
    const byPath = new Map(names);
    let changed = false;
    const updated = recentPlans.map(item => {
      const found = byPath.get(item.path);
      if (!found?.title || found.previous !== item.name || found.title === item.name) return item;
      changed = true;
      return { path: item.path, name: found.title };
    });
    if (changed) {
      recentPlans = updated;
      storeRecentPlans(recentPlans);
    }
  }

  let api = $state.raw<Backend | undefined>();
  let codeEditor = $state<Editor>();
  let previewEditor = $state<Editor>();
  let maximized = $state(false);
  let quickOpen = $state(false);
  let idsShown = $state(localStorage.getItem("bt-show-request-ids") === "1");
  function toggleIds() {
    idsShown = !idsShown;
    localStorage.setItem("bt-show-request-ids", idsShown ? "1" : "0");
  }

  // The project: the source text is the single source of truth for both views. The editor holds
  // one of its files at a time: `path` and `text` are that file, `plan` is the project's
  // breaktest.config.ts (or the plan file), and other files' unsaved text waits in `others`.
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
  let view = $state<"code" | "ui">(localStorage.getItem("bt-editor-view") === "ui" ? "ui" : "code");
  $effect(() => { localStorage.setItem("bt-editor-view", view); });
  // The files beside the plan, for the explorer's file tree.
  let files = $state<FileEntry[]>([]);
  // Flags set by hand from the explorer's menu; they clear when the plan changes.
  let flags = $state<string[]>([]);
  // Pattern flags: they follow the plan as it changes, and are never saved.
  let flagSets = $state<FlagSet[]>([]);
  let flagsOpen = $state(false);
  let flagResults = $state<Record<number, { keys: string[]; error?: string }>>({});
  let selected = $state.raw<OutlineNode | null>(null);
  /** A file too large for the editor, picked in the file tree: its first lines, read-only. */
  let filePreview = $state.raw<(FileHead & { file: string }) | null>(null);
  /** The largest file (bytes) that opens in the editor (a 57 MB CSV: 150 ms in the browser
   *  preview, about a second in a debug desktop build). Larger ones show a preview. */
  const EDIT_AT_ONCE = 64 * 1024 * 1024;
  /** How much of a file too large for the editor the preview reads: some thousands of CSV rows. */
  const PREVIEW_BYTES = 256 * 1024;
  const lineCount = (text: string) => { let lines = 0; for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1)) lines++; return lines; };
  let message = $state("");

  // The run the engine is on, or was on last: a validation shows in the validation window,
  // a load run in the dock.
  let runMode = $state<"validate" | "run" | null>(null);

  let running = $state(false);
  let engineInfo = $state("");
  let stopping = $state(false);
  let forceStopping = $state(false);
  let rawPoints = $state.raw(new Map<string, RawSamples>());
  let runPrecision = $state<import("./lib/backend").MetricsPrecision>();
  let errorHistory = $state.raw<import("./lib/backend").ErrorHistory | null>(null);
  let runErrors = $state.raw<import("./lib/backend").RunError[]>([]);
  let runStartMs=$state(0);
  let localStartup=$state("engine");
  let runPausedAt = $state<number>();
  let workload = $state.raw<{start:number; duration:number}>();
  // Engine time places samples. The browser's monotonic clock advances the viewport between them.
  let metricClock = $state.raw<{engineSeconds:number; zeroAt:number} | null>(null);
  const metricStartMs = $derived(runStartMs + (metricClock?.engineSeconds ?? 0)*1000);
  function observeMetric(engineSeconds:number) {
    metricClock = standaloneMetricClock(metricClock, engineSeconds, performance.now());
    return Math.max(0,engineSeconds-metricClock.engineSeconds);
  }
  function addTick(event:Tick) {
    const {recentErrors,rows,...tick}=event;
    if(recentErrors?.length) runErrors=[...recentErrors,...runErrors].sort((a,b)=>b.endMs-a.endMs).slice(0,20);
    if (!event.finished && !metricClock && !event.users && !event.requests && !event.errors && !rows.length) return;
    const seconds = observeMetric(event.seconds);
    collectPoints(rows);
    const totals=rows.map(({points,...row})=>row);
    ticks = compactLiveTicks([...ticks, {...tick,seconds,rows:totals}]);
  }
  let scatterKey: string|null=null;
  let liveScatter = new LiveScatter();
  let scatterCommands = Promise.resolve();
  let savedRun=$state<{id:string;startMs:number}|null>(null);
  // The stored run the engine is writing, from the moment it is created: notes can be pinned during the run.
  let liveRunId=$state<string|null>(null);
  // A saved run's samples, read for the period the scatter shows.
  let savedScatterState=$state.raw<ScatterState>({points:new Map(),loading:false,message:""});
  const savedScatter=new ScatterLoader(state=>{savedScatterState=state; rawPoints=state.points;});
  function selectScatter(key:string|null,range?:[number,number]) {
    if(savedRun && api && plan && key) {
      const offset=(metricStartMs-savedRun.startMs)/1000;
      const windowRange: [number,number]|undefined=range ? [range[0]+offset,range[1]+offset] : undefined;
      const backend=api, path=plan, id=savedRun.id;
      savedScatter.select(key,()=>backend.historicalScatter(path,id,JSON.parse(key),windowRange));
      return;
    }
    savedScatter.select(null,null);
    cancelPoints(); scatterKey=key; rawPoints=new Map(); liveScatter=new LiveScatter();
    scatterCommands=scatterCommands.then(async()=>{
      if(activeRun) await api?.scatter(key ? JSON.parse(key) : null);
    }).catch(error=>appendRunLog(String(error)));
  }
  let pointFrame:(()=>void)|null=null;
  function cancelPoints() { pointFrame?.(); pointFrame=null; }
  function collectPoints(rows:import("./lib/backend").RawRows) {
    if(!scatterKey) return;
    for(const row of rows) {
      if(row.points?.length && JSON.stringify([row.kind,row.name,row.parent ?? null])===scatterKey) {
        liveScatter.queue(row.points);
        pointFrame ??= nextFrame(()=>{
          pointFrame=null;
          if (scatterKey) rawPoints = new Map([[scatterKey, rawSamples(liveScatter.flush())]]);
        });
      }
    }
  }
  let ticks = $state.raw<Tick[]>([]);
  import { failedOnlyThresholds, failedRules, savedThresholdRuns, recentThresholdRuns, type RecentRun, type RecentRuns } from "./lib/thresholds";
  import { monitoredProject, type MonitoredProject } from "./lib/server-limits";
  let baselineKey = "";
  let recentRuns = $state.raw<Record<string, RecentRun[]>>({});
  function runsFor(key: string): RecentRun[] {
    if (recentRuns[key]) return recentRuns[key];
    try {
      const saved = JSON.parse(localStorage.getItem(key) ?? "[]");
      return Array.isArray(saved) ? saved : [];
    } catch { return []; }
  }
  const historyKey = (project: string, test: string) => "bt-threshold-runs:" + JSON.stringify([project, test]);
  setContext<RecentRuns>(recentThresholdRuns, async test => {
    void historyRevision;
    if (!plan || !api) return [];
    const cached = runsFor(historyKey(plan, test));
    try {
      const saved = await savedThresholdRuns(api, plan, test);
      return saved.length ? saved : cached;
    } catch (error) {
      if (cached.length) return cached;
      throw error;
    }
  });
  setContext<MonitoredProject>(monitoredProject, () => plan ?? "");
  function rememberRun(result: Summary) {
    if (!baselineKey || result.scriptErrors || result.csv?.error || result.written?.error || !result.thresholdBaseline?.length) return;
    const recent = [{ at: Date.now(), observations: result.thresholdBaseline }, ...runsFor(baselineKey)].slice(0, 3);
    recentRuns = { ...recentRuns, [baselineKey]: recent };
    try { localStorage.setItem(baselineKey, JSON.stringify(recent)); } catch { /* Still available for this session. */ }
  }
  let summary = $state<Summary | null>(null);
  let logs = $state<string[]>([]);
  let exitCode = $state<number | null | undefined>(undefined);
  let validationChoice = $state("");
  let savedProfile = $state<string | null>(null);
  const validationSelection = $derived(validationProfiles(checked.outline, savedProfile));
  function rememberProfile(profile: string) {
    savedProfile = profile;
    localStorage.setItem("bt-validation-profile:" + plan, profile);
  }
  /** The target picked in the validation's dropdown, and the flow the user was on then. */
  let targetPick: TargetPick = null;
  const validationFlows = $derived(checked.outline.filter(n => n.kind === "flow"));
  const validationTarget = $derived(validationFlows.some(n => n.detail === validationChoice) || ["all-sequential","all-parallel"].includes(validationChoice) ? validationChoice : validationFlows.find(n => n.file === activeFile)?.detail ?? validationFlows[0]?.detail ?? "all-sequential");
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
  function appendRunLog(message: string, time = new Date()) {
    const line = timestampLog(message, time);
    if (runMode === "validate") queueValidation({ type: "log", line });
    else {
      logs.push(line);
      if (logs.length > MAX_LOG_LINES) logs.splice(0, logs.length - MAX_LOG_LINES);
    }
  }

  // Keep the source local to the inspector. Detached validation requests the same
  // detail on demand, without adding project text to the result stream.
  const actionFiles = new SvelteMap<string, string | null>();
  const actionReads = new Map<string, Promise<void>>();
  const actionAt = (sample: Sample) => actionLocation(sample, plan ? nameOf(plan) : "", savedFiles);
  function loadActionFile(sample: Sample) {
    const at = actionAt(sample);
    if (!at || !api || !plan || actionFiles.has(at.file)) return;
    const { file } = at;
    let read = actionReads.get(file);
    if (!read) {
      const source = file === activeFile ? Promise.resolve(savedText) : api.readFile(absOf(file), false);
      read = source.catch(() => null).then(value => {
        if (actionReads.get(file) === read) actionFiles.set(file, value);
      });
      actionReads.set(file, read);
    }
    return read;
  }
  const validationDetails = {
    get(sample: Sample) {
      const at = actionAt(sample);
      if (!at) return sample;
      const source = actionFiles.get(at.file);
      if (source === undefined) return null;
      return { ...sample, actionCode: source && actionCall(source, at.line, at.method) };
    },
    want: loadActionFile,
  };

  const responseDiffs = new ValidationDiffs();
  onDestroy(() => responseDiffs.reset());
  function dispatch(action: Action) {
    let before = action.type === "events" ? validation.samples.length : 0;
    if (action.type === "reset" || action.type === "clear") responseDiffs.reset();
    if (action.type === "replace") {
      // Chat sends growing snapshots of the same validation. Keep finished and in-flight
      // comparisons when the recorded and actual response inputs still match at each index.
      const old = validation.samples;
      if (validation.agent && old.length <= action.samples.length && old.every((item, i) => {
        const fresh = action.samples[i];
        if ("flow" in item || "flow" in fresh) return "flow" in item && "flow" in fresh && item.flow === fresh.flow;
        return item.kind === fresh.kind && item.rec === fresh.rec && item.status === fresh.status
          && item.responseHeaders === fresh.responseHeaders && item.responseBody === fresh.responseBody
          && item.responseStats?.decodedBytes === fresh.responseStats?.decodedBytes;
      })) {
        before = old.length;
        for (let i = 0; i < before; i++) {
          const prev = old[i], fresh = action.samples[i];
          if ("kind" in prev && "kind" in fresh && prev.responseDiff !== undefined) fresh.responseDiff = prev.responseDiff;
        }
      } else responseDiffs.reset();
    }
    const run = validation.run;
    applyAction(validation, action);
    validationPick = pickAfter(validationPick, action, run, validation.run);
    // A new run is of the plan as it is now.
    if (validation.run !== run || action.type === "reset" || action.type === "clear") {
      editsAtRun = planEdits;
      actionFiles.clear();
      actionReads.clear();
    }
    // The detached window gets the results as light rows: their bodies stay here.
    if (replicaLive && host.session !== null) void validationLink?.send(publisher.actions(host.session, [action]));
    if (api && plan && (action.type === "events" || action.type === "replace")) {
      const project = plan, runId = validation.run;
      const items: { index: number; sample: Sample }[] = [];
      for (let index = before; index < validation.samples.length; index++) {
        const sample = validation.samples[index];
        if ("kind" in sample && sample.sourcePath?.[0] === "@action") void loadActionFile(sample);
        if ("kind" in sample && sample.kind === "request" && sample.rec) items.push({ index, sample });
      }
      responseDiffs.add(api, project, items, values => {
        if (plan === project) dispatch({ type: "responseDiff", run: runId, values });
      });
    }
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
  /** The flow the user is on: in the code editor the one the cursor is in (or the open file's
   * only one), else the one the explorer's selection is part of; null for none. */
  function flowContext(): string | null {
    if (view === "code" && codeEditor) {
      const at = codeEditor.cursor();
      return flowAt(checked.outline, activeFile, at === null ? null : sourceOffset(text, at));
    }
    return selected ? flowOfNode(tree, selected) : flowAt(checked.outline, activeFile, null);
  }
  /** The validation comes forward: its target becomes the flow the user is on, unless they
   * picked one in its dropdown and have not gone to another flow since. Not during a run. */
  function preselectTarget() {
    if (running || starting) return;
    const next = preselect(validationChoice, targetPick, flowContext(), validationFlows.map((n) => n.detail));
    validationChoice = next.choice;
    targetPick = next.pick;
  }
  /** Shows the validation window: the floating panel, or the window of its own; `follow`
   * preselects the flow the user is on. */
  function openValidation(follow = true) {
    if (path === null) return;
    if (follow) preselectTarget();
    if (!validationDetached) { validationOpen = true; return; }
    // The preview's second tab stays where it is; the desktop window comes to the front.
    if (isPreview && replicaLive) return;
    void openValidationWindow(windowTitle(validation.planName)).catch((error) => { message = String(error); setDetached(false); validationOpen = true; });
  }
  function closeValidation() {
    validationPick = currentPick();
    validationOpen = false;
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
    if (result.ok && (edit.show || edit.add?.kind === "extract")) closeValidation();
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
  /** Searches the validation's results, here where they are whole. */
  const searchValidation = (query: SearchQuery, update: (progress: SearchProgress) => void) => runSearch(validation.samples, query, update);
  /** The detached window's search that runs, to stop when it asks for another. */
  let replicaSearch: (() => void) | null = null;
  /** What the user does in the validation window, here or in the detached one. */
  function handleCommand(command: ValidationCommand) {
    switch (command.type) {
      case "start": void start(true); break;
      case "stop": void stop(); break;
      case "pause": case "resume":
        // Only the window's own validation, which the engine reports back (`paused`, `resumed`).
        if (running && runMode === "validate" && !validation.agent) void api?.pause(command.type === "pause").catch((error) => { message = String(error); });
        break;
      case "profile":
        if (!running && plan && (!command.value || validationSelection.profiles.some(p => p.value === command.value))) {
          rememberProfile(command.value);
        }
        break;
      case "target":
        if (!running && plan && (validationFlows.some(n => n.detail === command.value) || ["all-sequential", "all-parallel"].includes(command.value))) {
          validationChoice = command.value;
          targetPick = { target: command.value, context: flowContext() };
          localStorage.setItem("bt-validation-target:" + plan, validationChoice);
        }
        break;
      case "options": {
        const turningOn = command.options.headed && !validation.options.headed;
        storeOptions(localStorage, command.options);
        dispatch({ type: "patch", fields: { options: command.options } });
        // Show browser with only the headless shell: offer full Chromium now, not a failed run later.
        // With browser servers elsewhere it has no effect, which is said instead.
        if (turningOn && api?.browserStatus) void api.browserStatus().then((status) => {
          if (offersChromium(status, true)) changeSupport({ type: "status", status, headed: true, pending: null });
          else if (headedNote(status)) dispatch({ type: "patch", fields: { notice: headedNote(status) } });
        }).catch(() => {});
        break;
      }
      case "samplerRewrite":
        void queued(async () => {
          const project = plan;
          const row = validation.samples[command.index];
          if (!project || command.run !== validation.run || !row || "flow" in row || row.kind !== "request") return;
          if (activeFile) await switchFile("");
          if (project !== plan || activeFile || command.run !== validation.run) throw new Error(PLAN_CHANGED);
          const next = insertSamplerRewrite(text, command.pattern, command.replacement);
          const notice = next === text ? "This sampler name rewrite already exists." : "Added sampler name rewrite to the project configuration.";
          if (next !== text) await showEdit(next, null);
          dispatch({ type: "patch", fields: { notice } });
        }).catch(error => dispatch({ type: "patch", fields: { notice: String(error) } }));
        break;
      case "allowBrowserError":
        void queued(() => addValidationAllowance(command)).catch(error => {
          dispatch({ type: "patch", fields: { notice: String(error) } });
        });
        break;
      case "blockBrowserRequest":
        void queued(() => addValidationBlock(command)).catch(error => {
          dispatch({ type: "patch", fields: { notice: String(error).replace(/^Error: /, "") } });
        });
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
      case "focus": preselectTarget(); break;
      case "search": {
        replicaSearch?.();
        replicaSearch = null;
        if (!command.query) break;
        // What it has found so far goes over a few times a second, and once at the end.
        const id = command.id;
        let sent = 0;
        replicaSearch = searchValidation(command.query, (progress) => {
          const now = performance.now();
          if (!progress.done && now - sent < 150) return;
          sent = now;
          void validationLink?.send({ kind: "search", id, progress });
        });
        break;
      }
      case "details": {
        // The whole result, which the detached window has only the light row of.
        const item = command.run === validation.run ? validation.samples[command.index] : undefined;
        const sample = item && !("flow" in item) ? ($state.snapshot(item) as Sample) : null;
        const reply = () => validationLink?.send({ kind: "details", run: command.run, index: command.index, sample: sample && validationDetails.get(sample) });
        const pending = sample && loadActionFile(sample);
        if (pending) void pending.then(reply);
        else void reply();
        break;
      }
      case "edit": {
        const { id, edit } = command;
        void editRequest(edit).catch((error): RequestEditResult => ({ ok: false, message: String(error) })).then((result) => {
          void validationLink?.send({ kind: "reply", id, result });
          // The request shows in the editor: that is in this window.
          if (result.ok && (edit.show || edit.add?.kind === "extract")) void focusMainWindow().catch(() => {});
        });
        break;
      }
      case "attach": reattach({ run: command.run, index: command.pick }); break;
      case "saveHttp": void saveAsHttpFlow(command.flow); break;
    }
  }
  // The validation window names the plan and knows when the engine is busy with a load run.
  $effect(() => {
    const fields = { ...validationSelection, flows: validationFlows.map(n=>({value:n.detail,label:n.label})), target:validationTarget, browser: validationBrowser(checked.browser, validationTarget), planName: checked.name ?? fileName, planPath: plan, busy: running && runMode !== "validate" };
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

  async function undoChatTurn(chat:string, turnId:string, files:string[]) {
    for (const file of files) {
      const target = base + "/" + file;
      const buffer = target === path ? {text,saved:savedText} : others[target];
      if (buffer && buffer.text !== buffer.saved) throw new Error("Save or discard your edits to " + file + " first.");
    }
    const state = await invoke<ChatState>("agent_undo", {path:plan, chat, turnId});
    await refreshFiles();
    for (const file of files) {
      const target = base + "/" + file;
      if (target !== plan && !savedFiles.has(file)) {
        if (path === target) await switchFile("");
        delete others[target];
      }
    }
    syncFromDisk(true);
    await diskSyncing;
    return state;
  }
  const inspectedNode = $derived(selected && (selected.file ?? "") === activeFile ? selected : null);
  let elementAgent = $state<ReturnType<typeof ElementAgent>>();
  async function referenceElement(node: OutlineNode, field: string) {
    const file = node.file ?? "";
    const trail = flatten(checked.outline).find(entry => nodeKey(entry.node) === nodeKey(node))?.trail ?? "";
    const source = await editorProject!.read(file);
    return elementReference(node as TypeScriptNode, file || nameOf(plan!), source, trail,
      field, validation.stale ? [] : validation.samples);
  }
  async function askAgent(prompt: string) {
    chatOpen.design = true;
    return assistant?.askAgent(prompt) ?? false;
  }
  async function syncAgent() {
    if (!isDesktop || !path) return;
    // The agent reads and edits the files on disk, so they are saved first (as before a run).
    if (dirty && !(await save())) throw new Error(message || "The project could not be saved");
    await publishBridge(snapshotNow());
  }
  /** The name of a file of the plan as the user knows it: relative to the project folder. */
  const nameOf = (file: string) => (base && file.startsWith(`${base}/`) ? file.slice(base.length + 1) : file.split(/[\\/]/).pop() ?? file);
  // Conflicts asked about, by file, with the text on disk then: not asked again for that text.
  const askedConflicts = new Map<string, string>();
  let diskPoint = "";
  let diskSyncing: Promise<void> | null = null;
  let diskAgain: boolean | null = null;
  /** Reads the files in the editor again after the chat agent changed files on disk: a buffer without unsaved changes takes the new text (the file in the editor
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
    if (!api || !plan || !path) return;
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
        changed(fresh); savedText = fresh;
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
      if (file === path && sameText(text, disk)) { changed(disk); savedText = disk; }
      else if (others[file] && sameText(others[file].text, disk)) others[file] = { text: disk, saved: disk };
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
  /** This page load, for the bridge: a reload counts `revision` from 0 again. */
  const bridgeSession = crypto.randomUUID();
  /** The log for the bridge: its last 100 lines, and the error lines before them (up to 100). */
  function recentLogs(lines: string[], tail = 100) {
    const from = Math.max(0, lines.length - tail);
    return [...lines.slice(0, from).filter(line => logLevel(line) === "Error").slice(-tail), ...lines.slice(from)];
  }
  /** What Studio shows, in short, for the bridge (chat-view.ts): the tab, and on Run and
   * Results what is on it. A load run under way, or the last one once it has ended, is named
   * under every tab. */
  function chatViewNow(): ChatView {
    const dashboard = activeRun || reviewLast;
    const id = savedRun?.id ?? liveRunId ?? undefined;
    const run: ChatView["run"] = dashboard
      ? { state: activeRun ? (stopping ? "stopping" : runPausedAt !== undefined ? "paused" : "running") : "finished", name: lastRun || undefined, test: selectedRunTest || undefined, ...(id ? { id } : {}), ...(section === "run" && runRange ? { range: runRange } : {}) }
      : { state: "setup", test: selectedRunTest || undefined };
    return { section, ...(section === "run" || dashboard ? { run } : {}), ...(section === "results" ? { results: resultsBrief } : {}) };
  }
  function snapshotNow() {
    const dirtyFiles = Object.fromEntries(Object.entries(others).filter(([, o]) => o.text !== o.saved).map(([file, o]) => [file, o.text]));
    // The editor bridge needs response text and image metadata, not the image bytes: neither
    // a response's image nor a browser transaction's screenshot.
    // The inputs a validation kept (with real secrets) are not part of what the bridge gets.
    const samples = bridgeSamples(validation.samples, validation.run);
    const pageStats = runMode === "validate" ? bridgePageStats(validation.stats, validation.longFrames) : { stats: [], longFrames: [] };
    return { session: bridgeSession, validationTarget: validationTarget === "all-parallel" ? {parallel:true} : validationTarget === "all-sequential" ? {} : {flow:validationTarget}, path: plan, file: path, text, dirtyFiles, revision, selected, checked, view: chatViewNow(), validation: { samples, diagnostics: runMode === "validate" ? validation.diagnostics : [], console: runMode === "validate" ? (validation.console ?? []).slice(-500) : [], stats: pageStats.stats, longFrames: pageStats.longFrames, logs: recentLogs(runMode === "validate" ? validation.logs : logs), summary: lastSummary, running, agent: agentRun, mode: runMode, run: validation.run, exitCode: runMode === "validate" ? validation.exitCode : null } };
  }
  const bridgeTexts = new BridgeTexts();
  /** Publishes a snapshot to the bridge. A large text it already holds goes as what changed
   * in it (bridge-texts.ts); when the bridge no longer holds it, the texts go whole. */
  async function publishBridge(snapshot: ReturnType<typeof snapshotNow>) {
    try {
      await invoke("bridge_publish", { snapshot: bridgeTexts.encode(snapshot) });
    } catch (error) {
      if (String(error) !== RESEND) throw error;
      bridgeTexts.clear();
      await invoke("bridge_publish", { snapshot: bridgeTexts.encode(snapshot) });
    }
  }
  $effect(() => {
    if (!isDesktop || !path) return;
    const snapshot = snapshotNow();
    const timer = setTimeout(() => { void publishBridge(snapshot).catch(error => { message = String(error); }); }, 100);
    return () => clearTimeout(timer);
  });
  let tracePrompts = $state<string[]>([]);
  function dismissTrace(reply: string) { tracePrompts = tracePrompts.filter(id => id !== reply); }
  onMount(() => {
    if (!isDesktop) return;
    let disposed = false;
    const removers: (() => void)[] = [];
    const keep = (off: () => void) => { if (disposed) off(); else removers.push(off); };
    void import("@tauri-apps/api/webview").then(({getCurrentWebview})=>getCurrentWebview().onDragDropEvent(async ({payload})=>{
      if(payload.type!=="drop") return;
      const el=document.elementFromPoint(payload.position.x/devicePixelRatio,payload.position.y/devicePixelRatio);
      const folder=el?.closest<HTMLElement>("[data-project-folder]")?.dataset.projectFolder;
      // A packed project dropped on the window opens; on an explorer folder it is copied in.
      const pack=droppedPack(payload.paths, !!base && folder!==undefined);
      if(pack){ void openPath(pack); return; }
      if(!base || folder===undefined)return;
      const root=base, failures:string[]=[];
      for(const source of payload.paths) {
        const name=source.split(/[\\/]/).pop();
        try {await invoke("add_project_entry",{root,folder,name,source});}
        catch(e){failures.push(String(e));}
      }
      await refreshFiles(); clearTimeout(checkTimer); await recheck();
      message=failures.length ? failures.join("\n") : "Imported "+payload.paths.length+" file(s)";
    })).then(keep).catch(e=>message=String(e));
    void listen<{path:string;result:{state:string;events:any[];exit:string|null}}>("bt-agent-validation", ({payload}) => {
      if (payload.path !== plan) return;
      const result = payload.result;
      // The chat's validation shows in the validation window, which is not opened for it:
      // The command palette can reopen the validation window.
      if (!agentRun || !running) { stopping = false; forceStopping = false; }
      runMode = "validate"; agentRun = true;
      running = result.state === "running" || result.state === "draining";
      dispatch({
        type: "replace",
        samples: result.events.filter(e=>e.type==="sample"||e.type==="flow").map(e=>e.type==="flow"?{flow:e.name}:e),
        diagnostics: result.events.filter(e=>e.type==="diagnostic"),
        console: result.events.filter(e=>e.type==="browserConsole"),
        stats: result.events.filter(e=>e.type==="browserStats"),
        longFrames: result.events.filter(e=>e.type==="browserLongFrame"),
        summary: [...result.events].reverse().find(e=>e.type==="summary") ?? null,
        logs: result.events.flatMap(e => {
          const lines = e.type === "stderr" || e.type === "stdout" ? [String(e.message)] : eventLogLines(e);
          return lines.map(line => timestampLog(line, new Date(e.capturedAtMs ?? Date.now())));
        }),
        running,
        phase: running ? "Validating from chat…" : "Validation from chat finished",
        exitCode: running ? null : result.exit?.includes("status: 0") ? 0 : 1,
      });
    }).then(keep);
    void listen<string>("traceparent-detected", ({payload}) => tracePrompts.push(payload)).then(keep);
    void listen<string>("traceparent-expired", ({payload}) => dismissTrace(payload)).then(keep);
    void listen<AgentAction>("bt-agent-action", ({ payload }) => { void agentAction(payload); }).then(keep);
    void listen("close-studio", () => { closingStudio = true; }).then(keep);
    void listen<string>("menu", ({ payload }) => menuAction(payload)).then(keep);
    void listen<ChatState>("bt-agent-chat", ({payload}) => {
      if (payload.path === plan && !payload.running && agentRun && running) {
        running = false;
        dispatch({ type: "patch", fields: { running: false, phase: "Agent finished; last validation output shown" } });
      }
      // The agent edits files on disk: read them again when a tool call has finished and when
      // the turn ends.
      if (payload.path === plan) {
        const point = syncPoint(payload.turns.at(-1), payload.running);
        if (point !== diskPoint) { diskPoint = point; syncFromDisk(!payload.running); }
      }
    }).then(keep);
    return () => {disposed = true;for(const off of removers)off();};
  });

  // Appearance: follow the system, or a choice kept between sessions.
  import { themes, savedTheme, applyTheme, type Theme } from "./lib/themes";
  import { dateFormats, dateTimeSettings, formatDateTime, setDateTimeSettings, timeFormats, timeZones } from "./lib/date-time";
  let theme = $state<Theme>(savedTheme());
  $effect(() => {
    applyTheme(theme);
    localStorage.setItem("bt-theme", theme);
  });
  let shareChartCursor = $state(true);
  let settingsOpen = $state(false);
  type SettingsTab = "general" | "display" | "recording" | "browser";
  let settingsTab = $state<SettingsTab>("general");
  const settingsTabs = $derived<{ id: SettingsTab; label: string }[]>([
    { id: "general", label: "General" },
    { id: "display", label: "Display" },
    { id: "recording", label: "Recording" },
    ...(api?.browserStatus ? [{ id: "browser" as const, label: "Browser" }] : []),
  ]);
  function settingsTabKey(event: KeyboardEvent) {
    const n = settingsTabs.length, at = settingsTabs.findIndex(tab => tab.id === settingsTab);
    const next = event.key === "ArrowRight" ? (at + 1) % n : event.key === "ArrowLeft" ? (at + n - 1) % n : event.key === "Home" ? 0 : event.key === "End" ? n - 1 : -1;
    if (next < 0) return;
    event.preventDefault();
    settingsTab = settingsTabs[next].id;
    document.getElementById("settings-tab-" + settingsTab)?.focus();
  }
  let dateTime = $state(dateTimeSettings());
  let settingsOpenedAt = $state(0);
  const zones = timeZones();
  let directory = $state("");
  let proxy = $state("");
  let recorderSettingsReady = $state(false);
  let caFolder = $state("");
  let caDays = $state<number>(DEFAULT_CA_DAYS);
  let appearance = $state<Theme>("system");
  let defaultAgent = $state(localStorage.getItem("bt-default-agent") ?? localStorage.getItem("bt-agent") ?? "codex");
  let agentPreference = $state("");
  let settingsError = $state("");
  const defaultDirectory = () => localStorage.getItem("bt-directory") || undefined;
  // Set when the saved recorder settings could not be read: the dialog then offers the defaults,
  // and saving replaces the unreadable file, so the other settings can still be saved.
  let recorderSettingsError = $state("");
  // Browser support: the notice that offers `bt browser install` when what is about to run
  // drives a browser and the engine says it is not installed (browser-support.ts).
  let support = $state(supportIdle());
  let supportShown = $state(false);
  function changeSupport(event: SupportEvent) {
    support = reduceSupport(support, event);
    if (event.type === "status") supportShown = support.phase === "missing" || supportShown && support.phase !== "idle";
  }
  /** Whether browser support covers a run (`headed` or not); when not, the notice says so and keeps `pending` to start once installed. Without the engine's status bt itself reports what is missing. */
  async function browserReady(headed: boolean, pending: Pending): Promise<boolean> {
    if (!api?.browserStatus) return true;
    try {
      const status = await api.browserStatus();
      changeSupport({ type: "status", status, headed, pending });
      return supportNeed(status, headed) === "none";
    } catch { return true; }
  }
  /** What browser support a run of the chat lacks, or "": the notice is left alone. */
  async function chatBrowserMissing(headed: boolean): Promise<string> {
    if (!api?.browserStatus) return "";
    try { return browserMissing(await api.browserStatus(), headed); } catch { return ""; }
  }
  async function refreshSupport(fresh: boolean) {
    if (!api?.browserStatus) return;
    try { changeSupport({ type: "status", status: await api.browserStatus(fresh), headed: !!support.pending?.validate && validation.options.headed }); } catch { /* the settings show what is known */ }
  }
  async function installSupport(choice: Choice) {
    if (!api?.browserInstall) return;
    changeSupport({ type: "install", choice });
    supportShown = true;
    try {
      await api.browserInstall(choice === "headless", (event) => {
        changeSupport(event.type === "line" ? { type: "line", line: event.line } : { type: "done", ok: event.ok, cancelled: event.cancelled, error: event.error });
        if (event.type === "done" && event.ok) void refreshSupport(true);
      });
    } catch (error) { changeSupport({ type: "done", ok: false, cancelled: false, error: String(error) }); }
  }
  function continueAfterSupport(anyway = false) {
    const pending = support.pending;
    changeSupport({ type: "dismiss" });
    supportShown = false;
    if (pending) void start(pending.validate, pending.test, anyway);
  }

  // Studio's updates (update.ts): a check soon after start and every few hours while the
  // preference is on, the offer shown once per version, the footer's button while one is known.
  let update = $state(updateInitial());
  let updateAuto = $state(true);
  let updateChecking = $state(false);
  let updateResult = $state("");
  /** When a check was last tried, answered or not: focusing the window checks only when it is long ago. */
  let updateTriedAt = Date.now();
  let stopUpdateChecks = () => {};
  function changeUpdate(action: UpdateAction) { update = reduceUpdate(update, action); }
  /** A check of its own: a failure (offline, the site down) is only logged by the shell. */
  async function checkForUpdate() {
    if (!api?.updateCheck) return;
    updateTriedAt = Date.now();
    try {
      const check = await api.updateCheck();
      changeUpdate({ type: "checked", check, offer: offerOnce(check, localStorage) });
    } catch { /* tried again at the next interval */ }
  }
  function scheduleUpdateChecks() {
    if (!api?.updateCheck) return;
    const due = () => { if (autoUpdate(localStorage)) void checkForUpdate(); };
    const first = setTimeout(due, FIRST_CHECK_MS);
    const every = setInterval(due, CHECK_EVERY_MS);
    const focus = () => { if (dueOnFocus(updateTriedAt, Date.now())) due(); };
    window.addEventListener("focus", focus);
    stopUpdateChecks = () => { clearTimeout(first); clearInterval(every); window.removeEventListener("focus", focus); };
  }
  onDestroy(() => stopUpdateChecks());
  /** How the last install ended (the Windows setup runs after Studio closed): told once. */
  async function reportLastUpdate() {
    try {
      const report = await api?.updateReported?.();
      if (report) changeUpdate({ type: "reported", report });
    } catch { /* nothing to tell */ }
  }
  /** Check for updates now, from the settings: the answer is shown there, with Install when there is one. */
  async function checkUpdatesNow() {
    if (!api?.updateCheck) return;
    updateChecking = true; updateResult = "";
    updateTriedAt = Date.now();
    try {
      const check = await api.updateCheck();
      changeUpdate({ type: "checked", check, offer: false });
      updateResult = checkMessage(check);
    } catch (error) { updateResult = `Could not check for updates: ${error}`; }
    finally { updateChecking = false; }
  }
  async function installUpdate() {
    const version = update.check?.latest;
    if (!api?.updateInstall || !version || running || generators.busy || holdsMachines) return;
    // Studio restarts to install: what is not saved would be lost.
    if (dirty && !(await save())) { changeUpdate({ type: "refused", error: `Your changes could not be saved${message ? ` (${message})` : ""}, so the update did not start.` }); return; }
    changeUpdate({ type: "install" });
    try { await api.updateInstall(version, (event) => changeUpdate(event)); }
    catch (error) { changeUpdate({ type: "refused", error: String(error) }); }
  }
  function openUpdatePage(page: "download" | "changes") { void api?.updateOpenPage?.(page).catch((error) => { message = String(error); }); }

  async function openSettings() {
    directory = defaultDirectory() ?? ""; proxy = localStorage.getItem("bt-proxy") ?? "";
    updateAuto = autoUpdate(localStorage); updateResult = "";
    recorderSettingsReady = false; recorderSettingsError = "";
    shareChartCursor = $sharedCrosshair;
    dateTime = dateTimeSettings(); settingsOpenedAt = Date.now();
    if (!settingsTabs.some(tab => tab.id === settingsTab)) settingsTab = "general";
    appearance = theme; agentPreference = defaultAgent; settingsError = ""; settingsOpen = true;
    void refreshSupport(true);
    try {
      const settings = await loadRecorderSettings();
      caFolder = settings.caDir;
      caDays = settings.caDays;
    } catch (error) {
      caFolder = ""; caDays = DEFAULT_CA_DAYS;
      recorderSettingsError = String(error);
    } finally { recorderSettingsReady = true; }
  }
  async function saveSettings() {
    if (proxy.trim()) {
      try {
        const url = new URL(proxy.trim());
        if (url.protocol !== "http:" || url.pathname !== "/" || url.search || url.hash || url.username || url.password) throw new Error();
      } catch { settingsTab = "recording"; settingsError = "Enter an HTTP proxy URL such as http://localhost:8080."; return; }
    }
    if (!Number.isInteger(caDays) || caDays < 1 || caDays > 365) {
      settingsTab = "recording"; settingsError = "Choose a certificate lifetime between 1 and 365 whole days."; return;
    }
    try { await saveRecorderSettings({ caDir: caFolder, caDays }); }
    catch (error) { settingsError = String(error); return; }
    localStorage.setItem("bt-directory", directory.trim());
    localStorage.setItem("bt-proxy", proxy.trim());
    defaultAgent = agentPreference;
    localStorage.setItem("bt-default-agent", defaultAgent);
    setAutoUpdate(localStorage, updateAuto);
    setSharedCrosshair(shareChartCursor);
    setDateTimeSettings($state.snapshot(dateTime));
    theme = appearance; settingsOpen = false;
  }
  let runHistory = $state<ReturnType<typeof RunHistory>>();
  // For the chat: what the Results tab shows, the dashboard of the Run tab and the range its
  // charts are zoomed to.
  let resultsBrief = $state.raw<ResultsBrief>({shown:"list"});
  let runDashboard = $state<ReturnType<typeof Results>>();
  let runRange = $state.raw<TimeRange|null>(null);
  function openResultsList() {
    if (section === "results" && runHistory) {
      runHistory.showAllRuns();
    } else if (window.history.state?.studioResult) {
      window.history.pushState({...window.history.state, studioResult:null}, "");
    }
    section = "results";
  }
  let section = $state<"design"|"run"|"results">("design");
  // The chat panel is the same under every tab; whether it shows is kept per tab: beside the
  // editor from the start, beside a run or the results once it is opened there.
  let chatOpen = $state({design:true, run:false, results:false});
  let chatDetached = $state(false);
  const assistantOpen = $derived(chatOpen[section] && !chatDetached && !(section === "design" && maximized));
  function showChat(toggle = false) {
    if (section === "design" && maximized) { maximized = false; toggle = false; }
    if (chatDetached) assistant?.focus();
    else chatOpen[section] = !toggle || !chatOpen[section];
  }
  // The explorer on the right puts the chat on the left, under every tab.
  let outlineRight = $state(false);
  let runSetups: RunSetup[] = [];
  let selectedTest = $state(""), runTitle = $state(""), description = $state("");
  let lastRun = $state(""), reviewLast = $state(false), historyRevision = $state(0);
  let savingMonitoring=$state(false);
  const selectedRunTest = $derived(checked.tests.some(([id])=>id===selectedTest) ? selectedTest : "");
  $effect(() => {
    // Only adopt a fallback when nothing is selected yet. A selection that is
    // briefly missing (the test id is being edited) is kept, so it and the typed
    // run name and description are still there when the test reappears.
    if (!selectedTest && checked.tests.length) changeTest(checked.tests[0][0]);
  });
  const windowsShell = /win/i.test(navigator.platform);
  let commandField = $state<HTMLTextAreaElement>(null!);
  let commandPreview = $state("");
  let copyStatus = $state("");
  function showSelectedCommand() {
    try {
      showRunCommand(runCommand(plan!, {test:selectedRunTest, name:runTitle.trim() || selectedRunTest, description},
        localStorage.getItem("bt-proxy") ?? "", windowsShell,
        generators.enabled ? generators : undefined));
    } catch (error) {
      generators.error = String(error);
    }
  }
  function showRunCommand(command: string) {
    copyStatus = "";
    commandPreview = command;
  }
  async function copyRunCommand(field: HTMLTextAreaElement) {
    try {
      await navigator.clipboard.writeText(field.value);
      copyStatus = "Copied";
    } catch {
      field.focus();
      field.select();
      copyStatus = "Command selected. Press the copy shortcut to copy it.";
    }
  }
  const generators = new GeneratorSession(currentBuffers);
  const delivery = $derived(deliveryStatus(Object.values(generators.live)));
  /** Studio was asked to close while it has EC2 machines. */
  let closingStudio = $state(false);
  const holdsMachines = $derived(!!generators.cloud.pending || Object.keys(generators.cloud.machines).length > 0);

  async function refreshAssignments() {
    // A missing flow may have been restored outside Studio. Refresh the
    // editor diagnostics as well as the controller's on-disk flow plan.
    const project = plan, test = selectedRunTest;
    generators.inspected = false;
    try {
      await refreshFiles();
      await recheck();
      if (project === plan && test === selectedRunTest && !generators.busy)
        await generators.inspect();
    } catch (error) {
      generators.error = String(error);
    }
  }

  onMount(()=>{
    if(!isDesktop)return;
    const cleanup=generators.open(()=>{
      historyRevision++;
      // With an error, the Run tab shows it beside a link to the result.
      if(generators.path===plan && generators.result?.id && !generators.error) showEndedRun(generators.result.id);
    });
    return ()=>{void cleanup.then(stop=>stop())};
  });
  $effect(()=>{
    const test=selectedRunTest, project=plan;
    if(isDesktop && generators.loaded && project && section==="run"){
      untrack(()=>generators.select(project,test));
    }
  });
  const runTestNode = $derived(checked.outline.find(n => n.kind === "test" && n.label === selectedRunTest));
  let plannedLoad = $state("");
  $effect(() => {
    plannedLoad = "";
    const node = runTestNode;
    if (section !== "run" || activeRun || reviewLast || !node) return;
    let current = true;
    editorProject?.read(node.file ?? "").then(source => {
      if (!current) return;
      const model = formModel(source,node);
      if (!model || model.notes.length) return;
      const peaks = plannedPeaks(getIn(model.data, model.path));
      const labels = peaks.map(({model,peak}) => model === "closed"
        ? `${Math.ceil(peak).toLocaleString()} peak scheduled VUs`
        : `${peak.toLocaleString(undefined,{maximumSignificantDigits:4})} max new VUs/s`
      );
      const limit = getIn(model.data, [...model.path, "maxUsers"]);
      if (typeof limit === "number") labels.push(`${limit.toLocaleString()} VU test limit`);
      plannedLoad = labels.join(" · ");
    }).catch(() => {});
    return () => {current = false;};
  });
  function viewRunTest() {
    if (!runTestNode) return;
    section = "design";
    view = "ui";
    void select(runTestNode);
  }
  const activeRun = $derived(running && runMode==="run");
  /** The stored run the Run tab follows now, with its controls: opening it in Results leads there. */
  const followedRunId = $derived(activeRun ? liveRunId : generators.busy ? generators.runId ?? null : null);
  // The final tick ends the workload. The engine can still be sealing the results.
  const finalising = $derived(activeRun && ticks.at(-1)?.finished && !summary && !savedRun);
  function openRun() { section="run"; reviewLast=false; }
  function changeTest(test: string) {
    const last = runSetups.find(row => row.test === test);
    selectedTest = test;
    runTitle = last?.name ?? test;
    description = last?.description ?? "";
  }

  let entityError = $state("");

  let palette = $state(false);
  let importing = $state<false | "import" | "new-project">(false);
  let rulesOpen = $state(false);
  let recordingsOpen = $state(false);
  // A recording to start the import with: one given on the command line.
  let importFrom = $state<string | null>(null);
  // The HAR "Save as HTTP flow" wrote for the wizard: deleted when the wizard closes.
  let validationHarPath: string | null = null;
  /** Closes the import wizard, and deletes the HAR it was opened on for a validation. */
  function closeImport() {
    importing = false;
    importFrom = null;
    const file = validationHarPath;
    validationHarPath = null;
    if (file) void api?.validationHarDiscard(file).catch(() => {});
  }
  /** Writes the HAR of a browser flow of the validation shown; returns its path. The only use of
   * the validation's inputs, which stay in this window (see validation-export.ts): the HAR holds
   * a token for each secret. */
  function writeValidationHar(flow: string): Promise<string> {
    if (!api) return Promise.reject(new Error("Studio is not ready"));
    return api.validationHar(exportEvents($state.snapshot(validation.samples) as ValidationItem[], $state.snapshot(validation.inputs), flow), flow || undefined);
  }
  /** Saves a browser flow of the validation shown as an HTTP flow: writes its HAR and opens the
   * import wizard on it. */
  async function saveAsHttpFlow(flow: string) {
    if (!api || validation.running || importing) return;
    const blocked = exportBlocked(validation);
    if (blocked) { dispatch({ type: "patch", fields: { notice: blocked } }); return; }
    try {
      const file = await writeValidationHar(flow);
      validationHarPath = file;
      importFrom = file;
      importing = "import";
      if (validationDetached) void focusMainWindow().catch(() => {});
    } catch (error) {
      dispatch({ type: "patch", fields: { notice: String(error).replace(/^Error: /, "") } });
    }
  }
  /** What the chat asks Studio to do (bridge.rs `action`; agent-actions.ts), answered with
   * `bridge_action_done`: the reply or why not. */
  async function agentAction(action: AgentAction) {
    let reply: { result: unknown; error: string | null };
    try { reply = { result: await doAgentAction(action), error: null }; }
    catch (error) { reply = { result: null, error: String(error).replace(/^Error: /, "") }; }
    await invoke("bridge_action_done", { id: action.id, ...reply }).catch(() => {});
  }
  function doAgentAction({ kind, params }: AgentAction): Promise<unknown> {
    switch (kind) {
      case "open": return openForChat(params);
      case "screenshot": return Promise.resolve(chatScreenshot(validation, params));
      case "view": return viewForChat();
      case "run": return runForChat(params);
      case "stop": return stopForChat(params);
      case "validate": return validateForChat(params);
      case "save_http": return saveHttpForChat(params);
      default: return Promise.reject(new Error(unknownKind(kind)));
    }
  }
  /** Shows what the chat names as a click on it does, without bringing a window to the front;
   * the floating validation panel goes for the explorer and the editor it covers. */
  async function openForChat(params: Record<string, unknown>, expectedName?: string) {
    const project = plan;
    if (!plan) throw new Error("No project is open in Studio");
    await refreshFiles();
    const listedFiles = (function all(list: FileEntry[]): string[] { return list.flatMap((f) => f.dir ? all(f.children) : [f.path]); })(files);
    const runs = opensRuns(params) && api ? await api.history(plan) : [];
    if (project !== plan) throw new Error("Project changed.");
    const target = openTarget(params, { outline: checked.outline, files: listedFiles, samples: validation.samples, runs });
    if (target.kind === "run" || target.kind === "compare" || target.kind === "section") {
      if (validationOpen && !validationDetached) closeValidation();
      if (target.kind !== "section") {
        // The Results tab shows what the history entry names, as a click in its list leaves it.
        window.history.pushState({ ...window.history.state, studioResult: target.kind === "run" ? { plan, id: target.id } : { plan, compare: target.ids } }, "");
        if (section === "results") runHistory?.restore();
        section = "results";
        // Answered once the tab shows it, so what the chat reads next (view) is that.
        const ids = target.kind === "run" ? [target.id] : target.ids;
        const shown = await until(() => {
          const brief = resultsBrief;
          return section === "results" && (brief.run ? [brief.run.id] : brief.compare?.map((run) => run.id) ?? []).join("\n") === ids.join("\n");
        });
        if (!shown) throw new Error("Studio did not show it on the Results tab; look with studio_view");
      } else section = target.section;
      return { opened: target.opened };
    }
    if (target.kind === "result") {
      if (expectedName !== undefined && target.opened.name !== expectedName) {
        throw new Error("That sample no longer matches the current validation.");
      }
      validationPick = { run: validation.run, index: target.index };
      if (!validationDetached) { validationOpen = true; await tick(); validationView?.pick(target.index); }
      else if (replicaLive && host.session !== null) void validationLink?.send({ kind: "pick", run: validation.run, index: target.index });
      else openValidation(false);
      return { opened: target.opened };
    }
    if (validationOpen && !validationDetached) closeValidation();
    section = "design";
    if (target.kind === "node") await select(target.node, "scroll");
    else {
      await openProjectFile(target.file);
      if (target.line !== null) { await tick(); codeEditor?.goToLine(target.line, false); }
    }
    return { opened: target.opened };
  }
  async function openEvidence(reference: string) {
    const target = evidenceTarget(reference);
    if (!target) throw new Error("Invalid Studio reference.");
    const id = target.params.run;
    if (target.dashboard && typeof id === "string") {
      if (section === "run" && runDashboard && chatViewNow().run?.id === id) {
        runDashboard.showEvidence(target.dashboard);
        return;
      }
      if (section !== "results" || resultsBrief.run?.id !== id) await openForChat(target.params);
      if (!chatDetached) chatOpen[section] = true;
      if (!runHistory) throw new Error("Run is no longer open.");
      await runHistory.showEvidence(id, target.dashboard);
      return;
    }
    await openForChat(target.params, target.name);
    if (!chatDetached) chatOpen[section] = true;
  }
  /** What Studio shows, for the chat (chat-view.ts): the tab, and on Run and Results the
   * numbers on it as the user sees them. */
  async function viewForChat() {
    const view = chatViewNow();
    const hint = viewHint(view);
    // A load run under way is told with its numbers under every tab; one that ended, on Run.
    const log = () => recentLogs(logs, 30).map((line) => (line.length > 400 ? `${line.slice(0, 400)}…` : line));
    if (activeRun && section !== "run") {
      const last = ticks.at(-1);
      const going: DashboardShown = { range: null, offset: 0, seconds: last?.seconds ?? 0, users: last?.users ?? 0, peakUsers: null, requests: dashboardRequests(ticks, summary), errors: last?.errors ?? 0, rows: liveRows(ticks), ticks, errorList: runErrors, errorTypes: null, summary };
      view.run = { ...view.run!, ...dashboardDigest(going), log: log() } as ChatView["run"];
    }
    if (section === "design") return { ...view, design: { file: activeFile || (plan ? nameOf(plan) : null), selected: selected ? { kind: selected.kind, name: selected.label } : null, validation: validation.samples.length ? (running && runMode === "validate" ? "running" : "shown") : "none" }, hint };
    if (section === "results") return { ...view, results: { ...view.results, ...(await runHistory?.shown()) }, hint };
    if (runDashboard && (activeRun || reviewLast)) return { ...view, run: { ...view.run, ...dashboardDigest(runDashboard.shown()), log: log() }, hint };
    return { ...view, run: { ...view.run, tests: checked.tests.map(([id]) => id).slice(0, 50), ...(plannedLoad ? { plannedLoad } : {}), ...(lastRun ? { lastRun } : {}) }, hint };
  }
  /** Starts a load test as Start test does, on the Run tab, with the name and description the
   * chat gives its saved run; answers once the engine has started. */
  async function runForChat(params: Record<string, unknown>) {
    const run = chatLoadRun(params, checked.tests.map(([id]) => id));
    if (running || starting) throw new Error(running && runMode === "run" ? "A load test is already running in Studio: studio_view shows it, studio_stop stops it" : "A validation is running in Studio: wait for it, or stop it with studio_stop");
    // The Run tab's form shows what runs, and keeps it for the next run of this test.
    changeTest(run.test);
    if (run.name !== undefined) runTitle = run.name;
    if (run.description !== undefined) description = run.description;
    const why = await start(false, run.test, false, { target: validationTarget, options: { ...validation.options, headed: false } });
    if (why) throw new Error(why);
    // The chat follows the run in the snapshot (studio_view's wait): it says so at once.
    await publishBridge(snapshotNow()).catch(() => {});
    return { started: true, test: run.test, name: lastRun, state: "running", note: "The load test runs on Studio's Run tab. studio_view {wait} follows it (its numbers now, or once it has ended); studio_stop stops it." };
  }
  /** Stops what runs in Studio as the Stop button does: a load test (the second press forces
   * it) or Studio's own validation. */
  async function stopForChat(params: Record<string, unknown>) {
    const { presses, reply } = chatStop(params, { running, mode: runMode, agent: agentRun, stopping, forceStopping });
    for (let press = 0; press < presses; press++) await stop();
    // A stop the engine did not take leaves the run going, with why in its log.
    if (presses && running && !stopping) throw new Error(`Studio could not stop it: ${logs.at(-1) ?? "the engine did not answer"}`);
    await publishBridge(snapshotNow()).catch(() => {});
    return reply;
  }
  /** Starts a validation as the Validate button does, with the chat's target and options for
   * this run; answers once it has started, with the run's number in the snapshot. */
  async function validateForChat(params: Record<string, unknown>) {
    const run = chatRun(params, validationFlows.map((n) => n.detail), validation.options);
    const why = await start(true, null, false, run);
    if (why) throw new Error(why);
    // The chat follows the run in the snapshot: it has this run's number at once.
    await publishBridge(snapshotNow()).catch(() => {});
    const { headed, thinkTime, viewport, onError } = runOptions(run.options, validationBrowser(checked.browser, run.target));
    return { started: true, run: validation.run, flow: run.target.startsWith("all-") ? null : run.target, parallel: run.target === "all-parallel", options: { headed, thinkTime, viewport: viewport || null, onError } };
  }
  /** Saves a browser flow of the validation shown as an HTTP flow, as the import wizard does
   * with its defaults and the chat's options, without opening it. */
  function saveHttpForChat(params: Record<string, unknown>) {
    if (!api || !plan) throw new Error("No project is open in Studio");
    if (!root) throw new Error("Saving as an HTTP flow needs a project folder with breaktest.config.ts");
    const manifest = plan;
    return saveHttp(params, {
      state: validation,
      busy: importing ? "The import wizard is open in Studio: the user finishes or closes it first" : "",
      root: base, manifest, flows: validationFlows.map((n) => n.detail),
      api, writeHar: writeValidationHar,
      save: async () => !dirty || !!(await save()),
      show: async (imported, importNotes) => {
        const file = fileOf(imported);
        await openPath(manifest);
        const node = checked.outline.find((n) => n.file === file && n.kind === "flow");
        if (node) await select(node, "scroll");
        await collapseFlows();
        notes = importNotes;
        return node?.detail ?? null;
      },
    });
  }
  let notes = $state<string[]>([]);
  /** The heading of the notes sheet: after an import, or after unpacking a pack. */
  let notesTitle = $state("Import finished");
  let k6Result = $state<K6Import | null>(null);
  const k6Draft = $derived(k6Result ? k6Prompt(k6Result) : null);
  let draftingImport = $state(false);
  let draftError = $state("");
  function dismissNotes() {
    notes = [];
    notesTitle = "Import finished";
    k6Result = null;
    draftError = "";
  }

  async function analyzeRun(project: string, id: string) {
    if (project !== plan) throw new Error("Open the project that contains this run.");
    if (!chatAgents.length) throw new Error("Connect a coding agent to use Chat.");
    chatOpen[section] = true;
    await tick();
    if (project !== plan || !(await assistant?.importDraft(project, analysisPrompt(id)))) {
      throw new Error("Chat could not open a draft. Wait for Chat to load and try again.");
    }
  }

  async function finishImport(project: string, prompt: string) {
    if (draftingImport) return;
    draftingImport = true;
    draftError = "";
    try {
      if (plan !== project) throw new Error("Open the imported project to finish this migration.");
      section = "design";
      chatOpen.design = true;
      await tick();
      if (plan !== project || !(await assistant?.importDraft(project, prompt))) {
        throw new Error("Chat could not open a draft. Wait for Chat to load and try again.");
      }
      if (plan !== project) return;
      jmxOpen = false;
      dismissNotes();
    } catch (error) {
      draftError = errorText(error);
    } finally { draftingImport = false; }
  }
  /** A packed project (.btz) to unpack and open. */
  let packToOpen = $state<string | null>(null);
  // The report of the JMX opened last, and whether its sheet is showing.
  let jmx = $state<ReportImport | null>(null);
  let jmxOpen = $state(false);
  let exportOpen = $state(false);
  let singleFileOpen = $state(false);
  let saveAsOpen = $state(false);
  /** A JMX being converted, or why it could not be opened: shown over everything until done. */
  let jmxImport = $state<JmxImportState>(null);
  // Coding-agent CLIs on PATH (none in the browser), the one that translates imported scripts
  // (the chat's choice to start with), and the translations of the report's entries, by index.
  let chatAgents = $state<string[]>([]);
  const agents = $derived(chatAgents.filter(id => catalog.some(a => a.id === id && a.translation)));
  let translator = $state("");
  type Translation = { status: "running" | "done" | "failed"; message: string; notes?: string };
  let translations = $state<Record<number, Translation>>({});
  /** A translation started from the explorer, code or palette that could not be applied. */
  let translateFailure = $state<{ title: string; error: string } | null>(null);
  let ready = $state(false);
  let help = $state(false);
  let info = $state<"license" | "support" | null>(null);
  let linkError = $state("");
  let infoDialog = $state<HTMLDialogElement>();
  let paletteButton: HTMLButtonElement;
  async function showInfo(page: "license" | "support", opener?: HTMLButtonElement) {
    // WebKit doesn't focus clicked buttons. Give close() a stable return target,
    // including when the command palette is about to unmount.
    if (!info) opener?.focus({ preventScroll: true });
    linkError = "";
    info = page;
    await tick();
    infoDialog?.querySelector("h2")?.focus();
  }
  function closeInfo() {
    // Restore focus before unmounting. A queued close event can outlive a reopen.
    infoDialog?.close();
    info = null;
    linkError = "";
  }
  function dismissInfoBackdrop(event: MouseEvent) {
    if (!infoDialog || event.target !== infoDialog) return;
    // Backdrop clicks target the dialog too. Leave clicks on its padding alone.
    const { left, right, top, bottom } = infoDialog.getBoundingClientRect();
    if (event.clientX < left || event.clientX >= right || event.clientY < top || event.clientY >= bottom) {
      closeInfo();
    }
  }
  async function openHelpLink(event: MouseEvent, link: keyof typeof helpLinks) {
    if (!isDesktop) return;
    event.preventDefault();
    linkError = "";
    try { await invoke("open_help_link", { link }); }
    catch { linkError = `Could not open ${helpLinks[link]}. Copy the address to open it manually.`; }
  }

  const dirty = $derived(text !== savedText || Object.values(others).some((o) => o.text !== o.saved));
  const root = $derived(checked.root ?? null);
  /** The folder files are named from: the project folder, or the folder of a plan file. */
  const base = $derived(root ?? (plan?.replace(/[\\/]?[^\\/]*$/, "") ?? ""));
  /** The explorer's tree: the plan's outline, then the files beside it. */
  let resultNodes = $state.raw<OutlineNode[]>([]);
  $effect(() => {
    void historyRevision;
    const project = plan;
    const backend = api;
    let current = true;
    resultNodes = [];
    if (project && backend && section === "design") backend.history(project,true).then(runs => {
      if (current) resultNodes = runs.map(run => ({
        kind: "result", label: run.name || run.test || run.id, detail: run.sizeBytes == null ? "" :
          run.sizeBytes < 1048576 ? Math.ceil(run.sizeBytes / 1024) + " KB" : Math.round(run.sizeBytes / 1048576) + " MB",
        path: ["@result",run.id], section: "files", line: 0, children: [],
      }));
    }).catch(error => { if (current) message = String(error); });
    return () => { current = false; };
  });
  const fileTree = $derived.by(() => {
    const nodes = fileNodes(files);
    if (!resultNodes.length) return nodes;
    let folder = nodes.find(node => node.kind === "folder" && node.file === "results");
    if (!folder) {
      [folder] = fileNodes([{name:"results", path:"results", dir:true, children:[], size:0}]);
      folder.path = ["@results"];
      nodes.push(folder);
    }
    folder.children = [...resultNodes, ...folder.children];
    return nodes;
  });
  function openExplorerResult(node: OutlineNode) { showResult(node.path[1]); }
  function showResult(id: string | undefined) {
    window.history.pushState({...window.history.state,studioResult:{plan,id}}, "");
    section = "results";
  }
  /** A run watched on the Run tab has ended and is saved: what is left to look at is its result.
   * The chat stays open beside it. */
  function showEndedRun(id: string) {
    if (section !== "run") return;
    chatOpen.results ||= chatOpen.run;
    showResult(id);
  }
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
  // The code editor's language service reads the other files of the project.
  const editorProject = $derived<EditorProject | undefined>(api && plan ? {
    async open(relative, pos) {
      const file = absOf(relative) === plan ? "" : relative;
      try {
        await switchFile(file);
        await tick();
        if (file === activeFile) codeEditor?.goToPosition(pos);
      } catch (error) { message = String(error); }
    },
    file: activeFile, mainLabel: plan.split(/[\\/]/).pop(),
    files: (function all(list: FileEntry[]): string[] { return list.flatMap((f) => f.dir ? all(f.children) : [absOf(f.path) === plan ? "" : f.path]); })(files),
    read: (file) => file === activeFile ? Promise.resolve(text) : others[absOf(file)] ? Promise.resolve(others[absOf(file)].text) : api!.readFile(absOf(file)),
    head: (file, maxBytes) => file === activeFile ? Promise.resolve(headOf(text, maxBytes).text) : others[absOf(file)] ? Promise.resolve(headOf(others[absOf(file)].text, maxBytes).text) : readHead(api!, absOf(file), maxBytes).then((head) => head.text),
    // A saved file is read again only when the listing says it changed on disk.
    stamp: (file) => {
      if (file === activeFile || others[absOf(file)]) return undefined;
      const entry = savedFiles.get(file);
      return entry?.modified != null ? `${absOf(file)}|${entry.size}|${entry.modified}` : undefined;
    },
  } : undefined);
  /** The listed files by path, with their size and time of change. */
  const savedFiles = $derived(new Map((function all(list: FileEntry[]): [string, FileEntry][] { return list.flatMap((f) => f.dir ? all(f.children) : [[absOf(f.path) === plan ? "" : f.path, f] as [string, FileEntry]]); })(files)));
  async function refreshFiles() {
    if (!api || plan === null) return;
    try { files = await api.listFiles(base); } catch { files = []; }
  }
  /** The project's files relative to its folder, for the forms (a profile's data files). */
  const projectFileList = $derived([...savedFiles.keys()].filter(Boolean));
  /** The config's text as Studio holds it, whichever file is in the editor: the forms read the
   *  profiles from it. A config not read yet in this session is read from disk. */
  let configRead = $state<{ path: string; text: string } | null>(null);
  const configText = $derived(plan === null ? undefined : activeFile === "" ? text : others[plan]?.text ?? (configRead?.path === plan ? configRead.text : undefined));
  $effect(() => {
    const main = plan;
    if (!api || main === null || activeFile === "" || others[main] || configRead?.path === main) return;
    api.readFile(main).then((read) => { if (plan === main) configRead = { path: main, text: read }; }, () => {});
  });
  /** Opens a file of the project (relative to its folder) as text, as picking it under Files does. */
  async function openProjectFile(file: string) {
    await refreshFiles();
    const find = (nodes: OutlineNode[]): OutlineNode | null => { for (const n of nodes) { if (n.kind === "file" && n.file === file) return n; const inside = find(n.children); if (inside) return inside; } return null; };
    const node = find(fileTree);
    if (node) await select(node); else message = `${file} is not in the project folder`;
  }
  // A file picked in the file tree shows as text in either mode.
  const textView = $derived(view === "code" || selected?.kind === "file");
  /** Whether the editor's place shows the preview of the picked file instead. */
  const previewShown = $derived(!!filePreview && selected?.kind === "file" && filePreview.file === (absOf(selected.file!) === plan ? "" : selected.file));
  let problemsOpen = $state(false);
  let lastProblem = $state<string | null>(null);
  let ignoredKeys = $state<string[]>([]);
  let dismissed = $state<string[]>([]);
  let confirmed = $state<string[]>([]);
  let previewProblems = $state.raw<Record<string, Diagnostic[]>>({});
  setContext<ExtractorReports>(extractorReports, {
    get request() {
      return selected?.kind === "request" && plan ? { node: selected, file: absOf(selected.file ?? "") } : null;
    },
    report(node, problems) {
      const key = nodeKey(node);
      if (problems.length || previewProblems[key]?.length) previewProblems = { ...previewProblems, [key]: problems };
    },
    hidden: problem => ignoredSet.has(problemKey(problem)),
  });

  $effect(() => {
    ignoredKeys = plan ? readIgnoredProblems(plan) : [];
    dismissed = [];
    confirmed = [];
    previewProblems = {};
    lastProblem = null;
    problemsOpen = false;
  });
  const ignoredSet = $derived(new Set([...ignoredKeys, ...dismissed]));
  const projectProblems = $derived([...new Map([...checked.diagnostics, ...Object.values(previewProblems).flat()].map(problem => [problemKey(problem), problem])).values()]);
  const visibleProblems = $derived(projectProblems.filter(problem => !ignoredSet.has(problemKey(problem))));
  const ignoredProblems = $derived(projectProblems.filter(problem => ignoredSet.has(problemKey(problem))));
  const activeDiagnostics = $derived(visibleProblems.filter(d => d.file === path));
  const errors = $derived(checked.diagnostics.filter((d) => d.severity === "error"));
  const visibleErrors = $derived(visibleProblems.filter(d => d.severity === "error").length);
  const visibleWarnings = $derived(visibleProblems.filter(d => d.severity === "warning").length);
  const editorFile = $derived(previewShown && filePreview ? filePreview.file : activeFile);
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

  // Keep only file names and stable explorer identities, never old syntax trees.
  let navigation = $state.raw<Navigation>({ places: [], index: -1 });
  let navigating = $state(false);
  /** Selections and explorer edits under way: one in another file opens that file first, which is
   * no place of its own. */
  let selecting = $state(0);
  async function asOneVisit<T>(run: () => Promise<T>): Promise<T> {
    untrack(() => selecting++);
    try { return await run(); } finally { selecting--; }
  }
  const position = $derived({
    file: editorFile,
    uid: selected && selected.kind !== "file" && (selected.file ?? "") === editorFile ? selected.uid : undefined,
  });
  $effect(() => {
    const current = position;
    if (plan && !navigating && !selecting) untrack(() => navigation = visitEditor(navigation, current));
  });
  const fileChoices = $derived(flatten(fileTree).filter(({node}) => node.kind === "file").map(({node}) => ({
    id: nodeKey(node), title: node.file!, run: () => void select(node),
  })));
  async function navigateEditor(direction: -1 | 1) {
    if (navigating) return;
    const project = plan;
    navigating = true;
    try {
      for (let i = navigation.index + direction; navigation.places[i]; i += direction) {
        const place = navigation.places[i];
        const node = place.uid === undefined
          ? findNode(fileTree, nodeKey({file: place.file || nameOf(plan!), path: ["@file"]}))
          : flatten(checked.outline).find(({node}) => node.uid === place.uid)?.node;
        if (!node) continue;
        await select(node);
        if (plan === project && position.file === place.file && position.uid === place.uid)
          navigation = { ...navigation, index: i };
        return;
      }
    } finally { navigating = false; }
  }
  async function editorAction(action: "find" | "format") {
    if (previewShown) { if (action === "find") previewEditor?.find(); return; }
    if (!textView) {
      view = "code";
      await tick();
      if (inspectedNode) revealNode(inspectedNode, false);
    }
    if (action === "find") codeEditor?.find();
    else await codeEditor?.format();
  }
  async function copyEditorPath(value: string) {
    try { await navigator.clipboard.writeText(value); message = "Copied " + value; }
    catch { message = "Could not copy the path."; }
  }

  let checkTimer: ReturnType<typeof setTimeout> | undefined;
  let checkRound = 0;
  function changed(next: string) {
    // The editor hands back the text it was given: nothing changed, nothing to check.
    if (next === text) return;
    text = next;
    projectTextChanged();
  }
  function projectTextChanged() {
    flags = []; revision++; planEdits++;
    previewProblems = {};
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
    if (pendingLine && view === "code") {
      const node = findNode(checked.outline, pendingLine.key), focus = pendingLine.focus;
      pendingLine = null;
      if (node) queueReveal(node, focus);
    }
    // Keep the selection on the same item when the text around it changed.
    // A test, profile or flow whose statement moved (an import was added above it) is found
    // by its kind and name in the same file.
    if (selected) {
      const was = selected;
      selected = findNode(tree, nodeKey(was))
        ?? (["test", "profile", "flow"].includes(was.kind) ? tree.find((n) => n.kind === was.kind && n.label === was.label && (n.file ?? "") === (was.file ?? "")) ?? null : null);
    }
    await tick();
    measure("render-check", start);
  }

  /** Whether the explorer's tree is that of the text in the editor: checked, or changed along
   * with the text by an explorer edit. Explorer edits need it. */
  const outlineCurrent = () => text === checkedText || text === outlineText;

  /** Edits made in the explorer, one after the other. */
  let editQueue: Promise<unknown> = Promise.resolve();
  function queued(edit: () => Promise<void>): Promise<void> {
    const run = () => asOneVisit(edit);
    const next = editQueue.then(run, run);
    editQueue = next.catch(() => {});
    return next;
  }
  /** Apply one editor transaction and reveal its selected outline row. */
  async function showEdit(next: string, outline: OutlineNode[] | null, select?: { file?: string; path: string[] } | null, restore = "") {
    // A check of the text before this edit, still on its way, must not put its tree back.
    checkRound++;
    // One undo step of its own, in the file it changed; undo from the explorer goes there.
    codeEditor?.isolateNextChange();
    if (next !== text) {
      explorerEdits.push({ file: activeFile, key: restore, after: select ? nodeKey(select) : "", beforeText: text, afterText: next });
      explorerRedos.length = 0;
    }
    if (outline) {
      checked = { ...checked, outline: reconcile(checked.outline, outline, lastShown) };
      // The tree is now that of `next`, no longer that of the checked text (undo goes back to
      // that text before this edit's check returns: the tree is not its tree).
      checkedText = null;
      outlineText = next;
      if (select !== undefined) outlineSelected = select ? nodeKey(select) : "";

    }
    const start = performance.now();
    // An edit that leaves the text as it was schedules no check; the tree still needs one.
    if (next === text) { clearTimeout(checkTimer); checkTimer = setTimeout(recheck, 0); }
    changed(next);
    if (select) selected = findNode(checked.outline, nodeKey(select)) ?? selected;
    else if (select === null) selected = null;
    outlineSelected = null;
    await tick();
    measure("render-text", start);
  }
  setContext<ProjectRewriteSettings>(rewriteSettingsKey, {
    get text() { return configText; },
    get samples() { return validation.samples; },
    edit(next) {
      const before = configText;
      if (!plan || before === undefined || before === next) return;
      if (!activeFile) { editInspectorSource(next); return; }
      // A flow's browser panel edits the project buffer while the flow stays selected.
      others[plan] = { text: next, saved: others[plan]?.saved ?? before };
      explorerEdits.push({ file: activeFile, key: selected ? nodeKey(selected) : "", after: "", beforeText: "", afterText: "",
        patches: [{ file: "", before, after: next }] });
      explorerRedos.length = 0;
      projectTextChanged();
    },
  });
  function editInspectorSource(next: string) {
    // Blurring a field and clicking Add can produce two edits before the debounced check.
    const outline = plan && path ? api?.preview?.(plan, path, next) : null;
    void showEdit(next, outline ?? null, selected, selected ? nodeKey(selected) : "");
  }
  async function showStep(edit:{text:string;at:number;cursor?:number}, original:OutlineNode, kind?:string) {
    const editedFile = path;
    const outline=api?.preview?.(plan!,editedFile!,edit.text);
    if(!outline) throw new Error("The project changed. Refresh the outline before editing.");
    const file=original.file ?? "";
    const target=kind ? nodeFrom(outline,file,edit.at,kind) : nodeNear(outline,file,edit.at);
    if (edit.cursor !== undefined) pendingLine = null;
    await showEdit(edit.text,outline,target,nodeKey(original));
    if (edit.cursor !== undefined) focusInsertion(editedFile, edit.text, edit.cursor);
  }
  function focusInsertion(file: string | null, source: string | null, cursor: number) {
    if (view !== "code" || file !== path || source !== text) return;
    // CodeMirror counts each line ending as one character.
    codeEditor?.goToPosition(source.slice(0, cursor).replaceAll("\r\n", "\n").length);
  }
  /** The explorer's selection while an edit is shown in the tree before the text follows. */
  let outlineSelected = $state<string | null>(null);

  /** The last explorer edit (its file, and the key of the element to select once it is undone)
   * and the last one undone: undo and redo from the explorer go to that file first. */
  type Rename = { kind: "test" | "profile"; from: string; to: string };
  type ExplorerEdit = { file: string; key: string; after: string; beforeText: string; afterText: string; patches?:Patch[]; rename?: Rename };
  const explorerEdits: ExplorerEdit[] = [], explorerRedos: ExplorerEdit[] = [];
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
  let entitySection = $state<Entity | null>(null);
  let newFolderParent=$state<string|null>(null), newFolderName=$state(""), folderError=$state("");
  async function createDirectory() {
    if (newFolderParent===null || !newFolderName.trim()) return;
    try {
      await invoke("add_project_entry",{root:base,folder:newFolderParent,name:newFolderName.trim(),source:null});
      await refreshFiles(); newFolderParent=null;
    } catch(e) {folderError=String(e);}
  }
  /** The explorer's New file and Rename dialog: a new file in `folder`, or a new name for `node`. */
  let fileDialog = $state<{ mode: "new"; folder: string; name: string; error: string; busy: boolean } | { mode: "rename"; node: OutlineNode; name: string; error: string; busy: boolean } | null>(null);
  function selectStem(input: HTMLInputElement) {
    // The name without its extension is selected, as in a file manager.
    const dot = input.value.lastIndexOf(".");
    input.focus();
    input.setSelectionRange(0, dot > 0 ? dot : input.value.length);
  }
  async function submitFileDialog() {
    const dialog = fileDialog;
    if (!dialog || !api || !plan || dialog.busy) return;
    const problem = nameError(dialog.name);
    if (problem) { dialog.error = problem; return; }
    dialog.busy = true;
    dialog.error = "";
    try {
      if (dialog.mode === "new") {
        const file = await api.createFile(base, dialog.folder, dialog.name.trim());
        if (fileDialog === dialog) fileDialog = null;
        searchDisk.clear();
        await openProjectFile(file);
        clearTimeout(checkTimer); await recheck();
        message = "Created " + file;
      } else {
        await queued(() => renameEntry(dialog.node, dialog.name.trim()));
        if (fileDialog === dialog) fileDialog = null;
      }
    } catch (error) { dialog.error = errorText(error); }
    finally { dialog.busy = false; }
  }
  /** Renames a file or folder of the project. Files open in the editor, unsaved edits and all,
   * follow it to the new name; the explorer and the check are refreshed. */
  async function renameEntry(node: OutlineNode, name: string) {
    if (!api || !plan || !node.file) return;
    const project = plan, root = base, from = node.file;
    // A selection or file switch on its way would land on the old name.
    ++selectSeq;
    ++switchSeq;
    const to = await api.renameEntry(root, from, name, project);
    if (plan !== project || to === from) return;
    const fromAbs = absOf(from), toAbs = absOf(to);
    if (path) path = renamedPath(path, fromAbs, toAbs) ?? path;
    activeFile = renamedPath(activeFile, from, to) ?? activeFile;
    for (const [file, entry] of Object.entries(others)) {
      const moved = renamedPath(file, fromAbs, toAbs);
      if (moved) { delete others[file]; others[moved] = entry; }
    }
    for (const edit of [...explorerEdits, ...explorerRedos]) edit.file = renamedPath(edit.file, from, to) ?? edit.file;
    const movedSelection = selected?.file != null && selected.path[0] === "@file" ? renamedPath(selected.file, from, to) : null;
    if (movedSelection) selected = { ...selected!, file: movedSelection, label: movedSelection.split("/").pop()! };
    outlineSelected = null;
    searchDisk.clear();
    await refreshFiles();
    clearTimeout(checkTimer);
    await recheck();
    message = `Renamed ${from} to ${to}`;
  }
  let entityName = $state("");
  async function projectSources() {
    const project = editorProject!;
    const names = [...new Set(["", ...project.files.filter(f => /\.ts$/.test(f) && !/(^|\/)(node_modules|recorded)\//.test(f))])];
    return Object.fromEntries(await Promise.all(names.map(async f => [f, await project.read(f)] as const)));
  }
  async function applyPatches(patches:Patch[], reverse=false) {
    await refreshFiles();
    const edits=reverse ? patches.slice().reverse().map(p=>({...p,before:p.after,after:p.before})) : patches;
    for(const p of edits){
      const present=p.file==="" || savedFiles.has(p.file);
      const value=present ? await editorProject!.read(p.file) : null;
      if(!sameText(value,p.before))throw new Error((p.file||"Configuration")+" changed. Refresh and try again.");
    }
    const applied:Patch[]=[];
    try {
      for(const p of edits){
        const target=absOf(p.file);
        if(p.before===null) await api!.save(target,p.after!);
        else if(p.after===null){
          const expected = activeFile===p.file ? savedText : others[target]?.saved ?? p.before;
          if(await api!.readFile(target)!==expected)throw new Error(p.file+" changed on disk.");
          if(activeFile===p.file)await switchFile("");
          await api!.deleteFile(target);
          delete others[target];
        } else {
          await switchFile(p.file);
          if(activeFile!==p.file || !sameText(text,p.before))throw new Error("The active file changed.");
          if (p.persist) {
            if (!sameText(savedText, p.before)) throw new Error("The saved configuration changed. Review it before continuing.");
            const written = withEndingsOf(p.after, savedText);
            await api!.save(target, written, savedText);
            savedText = written;
            p.after = written;
          }
          await tick(); codeEditor?.isolateNextChange(); changed(p.after); await tick();
        }
        applied.push(p);
      }
    } catch(error){
      if(applied.length)await applyPatches(applied,true);
      throw error;
    }
    await refreshFiles(); clearTimeout(checkTimer); await recheck();
  }
  /** What Studio remembers by name goes along with a renamed test or profile. */
  function followRename({ kind, from, to }: Rename) {
    if (kind === "test") { if (selectedTest === from) selectedTest = to; }
    else if (savedProfile === from) rememberProfile(to);
  }
  async function editEntities(patches:Patch[], key="", rename?: Rename) {
    const file=activeFile;
    const savedManifest = path === plan ? savedText : (plan && others[plan]?.saved) ?? patches.find(p => p.file === "")?.before;
    patches = prepareModuleRemoval(patches, savedManifest ?? undefined);
    await applyPatches(patches);
    if (rename) followRename(rename);
    explorerEdits.push({ file, key, after:"", beforeText:"", afterText:"", patches, rename });
    explorerRedos.length=0;
  }
  function renameSelectedEntity(kind: "test" | "profile", from: string, to: string) {
    return queued(async () => {
      try {
        const patches = (kind === "profile" ? renameProfile : renameTest)(await projectSources(), from, to);
        await editEntities(patches, "", { kind, from, to: to.trim() });
        const renamed = checked.outline.find(n => n.kind === kind && n.label === to.trim());
        if (renamed) await select(renamed, "scroll");
      } catch (error) { message = String(error); }
    });
  }
  let creatingEntity = $state(false);
  /** An addition to a collection with generated names, waiting for the user's Create anyway. */
  let unresolvedEntity = $state.raw<{ section: Entity; name: string; config: string }>();
  function closeEntityError() {
    entityError = "";
    unresolvedEntity = undefined;
  }
  /** The folder a new item goes in; empty for none. */
  let entityFolder = $state("");
  function beginEntity(section: Entity, folder = "") {
    entityFolder = folder;
    if (section === "tests" || section === "profiles") {
      void submitEntity(section, nextEntityName(checked.outline, section, configText));
      return;
    }
    entitySection = section;
    entityName = "";
    entityError = "";
  }
  function submitEntity(section = entitySection, name = entityName, confirmedConfig?: string) {
    if(!section || creatingEntity)return;
    creatingEntity=true;
    const folder = entityFolder;
    return queued(async()=>{
      try {
        const sources = await projectSources();
        let patches: Patch[];
        try {
          patches = createEntity(sources,checked.outline,section,name,confirmedConfig,flowDirectory(Object.keys(sources),section === "flows" ? folder : ""));
          if (folder && (section === "tests" || section === "profiles")) patches = createdIn(patches, section === "tests" ? "test" : "profile", name.trim(), folder);
        } catch (error) {
          if (!(error instanceof UnresolvedCollectionName)) throw error;
          unresolvedEntity = { section, name, config: sources[""] };
          entityError = error.message;
          return;
        }
        await editEntities(patches);
        forgetFilledFolders();
        entitySection=null; closeEntityError(); message="Added "+name.trim();
        const node=checked.outline.find(n=>n.section===section && n.label===name.trim());
        const block = patches.find(patch => patch.cursor !== undefined);
        if (section === "tests" || section === "profiles") view = "ui";
        if (view === "code" && block) {
          pendingLine = null;
          if (node) await select(node, "none");
          else await switchFile(block.file);
          await tick();
          focusInsertion(absOf(block.file), block.after, block.cursor!);
        } else if (node) await select(node, "scroll");
      }
      catch(error){unresolvedEntity=undefined;entityError=String(error);message=entityError;}
      finally{creatingEntity=false;}
    });
  }
  // --- Folders of tests, profiles and flows (folders.ts). One without items is not in the
  // project yet: Studio remembers it, per project, until something is put in it.
  let emptyFolders = $state.raw<EmptyFolder[]>([]);
  const emptyFoldersKey = (project: string) => "bt-empty-folders:" + project;
  $effect(() => {
    if (!plan) { emptyFolders = []; return; }
    try { emptyFolders = JSON.parse(localStorage.getItem(emptyFoldersKey(plan)) ?? "[]"); } catch { emptyFolders = []; }
  });
  function keepEmptyFolders(next: EmptyFolder[]) {
    emptyFolders = next;
    if (!plan) return;
    try { if (next.length) localStorage.setItem(emptyFoldersKey(plan), JSON.stringify(next)); else localStorage.removeItem(emptyFoldersKey(plan)); } catch { /* kept until Studio closes */ }
  }
  const SECTION_KINDS: Record<FolderSection, string> = { tests: "test", profiles: "profile", flows: "flow" };
  /** Forgets the folders that the project now has itself. One with only flows in it stays: the
   *  name typed for it is nowhere else, as the project has just a directory. */
  function forgetFilledFolders() {
    const names = new Set(projectFolders(checked.outline).map(({ name }) => name));
    const left = emptyFolders.filter(({ section, folder }) => !names.has(folder) || !checked.outline.some(node => node.kind === SECTION_KINDS[section] && folderOf(node) && withinFolder(folderKey(folderOf(node)), folderKey(folder))));
    if (left.length !== emptyFolders.length) keepEmptyFolders(left);
  }
  type FolderDialog = { title: string; action: string; name: string; error: string; busy: boolean;
    /** The folders to choose from, when items move into one. */ choose?: boolean; choice: string; submit: (name: string) => Promise<void> };
  const NEW_FOLDER = "\u0000new";
  let folderDialog = $state<FolderDialog | null>(null);
  async function submitFolderDialog() {
    const dialog = folderDialog;
    if (!dialog || dialog.busy) return;
    dialog.busy = true; dialog.error = "";
    try {
      await dialog.submit(dialog.choose && dialog.choice !== NEW_FOLDER ? dialog.choice : folderName(dialog.name));
      if (folderDialog === dialog) folderDialog = null;
    } catch (error) { dialog.error = errorText(error); }
    finally { dialog.busy = false; }
  }
  function newFolder(section: FolderSection, parent: string) {
    folderDialog = { title: parent ? `New folder in ${parent.replaceAll("/", " / ")}` : "New folder", action: "Create", name: "", error: "", busy: false, choice: "", submit: async name => {
      const folder = parent ? parent + "/" + name : name;
      if (projectFolders(checked.outline.filter(node => node.kind === SECTION_KINDS[section]), emptyFolders.filter(entry => entry.section === section)).some(known => known.key === folderKey(folder)))
        throw new Error(`${folder} already exists.`);
      keepEmptyFolders([...emptyFolders, { section, folder }]);
      message = `Created ${folder}. Studio keeps it until you put something in it.`;
    } };
  }
  /** Applies an edit of folders. Modules that move or go do so on disk at once, so the files that
   *  import them are saved with it, unless they had unsaved edits of their own: then the answer says to save them. */
  async function editFolders(patches: Patch[]): Promise<string> {
    if (patches.some(patch => patch.before === null || patch.after === null))
      for (const patch of patches) {
        if (patch.before === null || patch.after === null) continue;
        const target = absOf(patch.file), saved = path === target ? savedText : others[target]?.saved ?? patch.before;
        if (sameText(saved, patch.before)) patch.persist = true;
      }
    const left = new Set(patches.filter(patch => patch.after === null).map(patch => patch.file.slice(0, patch.file.lastIndexOf("/"))));
    await editEntities(patches);
    for (const folder of left) if (folder.startsWith("flows/")) await api!.pruneFolder(base, folder);
    if (!patches.some(patch => patch.before === null || patch.after === null)) return "";
    await refreshFiles();
    return patches.some(patch => patch.before !== null && patch.after !== null && !patch.persist) ? " · Save your changes to update the imports on disk" : "";
  }
  function moveItems(items: OutlineNode[], folder?: string): Promise<void> | void {
    if (!items.length) return;
    const go = async (folder: string) => {
      const sources = await projectSources();
      const patches = moveToFolder(sources, items, folder);
      if (!patches.length) return;
      // A module moves with every flow written in it.
      const files = new Set(items.flatMap(node => node.kind === "flow" && node.file ? [node.file] : []));
      const along = checked.outline.filter(node => node.kind === "flow" && files.has(node.file ?? "") && !items.some(item => nodeKey(item) === nodeKey(node)));
      const first = items[0], keep = first.kind === "flow" ? first.file!.split("/").pop()! : "";
      const unsaved = await editFolders(patches);
      if (folder && first.kind === "flow" && !projectFolders(checked.outline, emptyFolders).some(({ name }) => name === folder)) keepEmptyFolders([...emptyFolders, { section: "flows", folder }]);
      forgetFilledFolders();
      const moved = checked.outline.find(node => node.kind === first.kind && node.label === first.label && (!keep || node.file?.split("/").pop() === keep && folderKey(folderOf(node)) === folderKey(folder)));
      if (moved) await select(moved, "scroll");
      const what = items.length === 1 ? first.label : items.length + " items";
      offerUndo(folder ? `Moved ${what} to ${folder}` : `Moved ${what} out of its folder`, along.length ? ` · With ${along.map(node => node.label).join(", ")}, in the same file${unsaved}` : unsaved);
    };
    if (folder !== undefined) return queued(async () => { try { await go(folder); } catch (error) { message = entityError = errorText(error); } });
    const known = projectFolders(checked.outline, emptyFolders);
    folderDialog = { title: items.length === 1 ? `Move ${items[0].label} to a folder` : `Move ${items.length} items to a folder`, action: "Move", name: "", error: "", busy: false, choose: true,
      choice: known.length ? known.find(({ key }) => key !== folderKey(folderOf(items[0])))?.name ?? "" : NEW_FOLDER, submit: folder => queuedOrThrow(() => go(folder)) };
  }
  /** `queued`, with the error of the edit for the dialog that asked for it. */
  async function queuedOrThrow(edit: () => Promise<void>) {
    let failed: { error: unknown } | undefined;
    await queued(async () => { try { await edit(); } catch (error) { failed = { error }; } });
    if (failed) throw failed.error;
  }
  function beginRenameFolder(folder: OutlineNode) {
    const from = folder.detail, key = folderKey(from);
    folderDialog = { title: `Rename ${from.replaceAll("/", " / ")}`, action: "Rename", name: from, error: "", busy: false, choice: "", submit: to => queuedOrThrow(async () => {
      const patches = renameFolder(await projectSources(), from, to);
      const unsaved = patches.length ? await editFolders(patches) : "";
      keepEmptyFolders(emptyFolders.map(entry => withinFolder(folderKey(entry.folder), key) ? { ...entry, folder: [to, ...entry.folder.split("/").slice(key.split("/").length)].join("/") } : entry));
      if (patches.length) offerUndo(`Renamed ${from} to ${to}`, unsaved); else message = `Renamed ${from} to ${to}`;
    }) };
  }
  function removeFolder(folder: OutlineNode) {
    return queued(async () => {
      try {
        const key = folderKey(folder.detail), gone = deleteFolder(await projectSources(), folder.detail);
        let unsaved = "";
        if (gone.patches.length) {
          const list = (what: string, names: string[]) => names.length ? [`${what}: ${names.join(", ")}`] : [];
          const other = projectFileList.filter(file => /^flows\/.+\//.test(file) && !gone.files.includes(file) && withinFolder(folderKey(file.slice(6, file.lastIndexOf("/"))), key));
          if (!await api!.confirm({ title: `Delete folder ${folder.detail.replaceAll("/", " / ")}?`, message: "Everything in it is deleted, also in the other sections. Saved results are kept.", details: [
            ...list("Tests", gone.tests), ...list("Profiles", gone.profiles), ...list("Flows", gone.flows), ...list("Files", gone.files),
            ...list("Used outside the folder. Taken out of these tests", gone.updatedTests),
            ...list("Used outside the folder. These tests would have no flows and are deleted too", gone.removedTests),
            ...list("Not deleted", other),
          ], confirm: "Delete", danger: true })) return;
          selected = null; outlineSelected = null;
          unsaved = await editFolders(gone.patches);
        }
        keepEmptyFolders(emptyFolders.filter(entry => !withinFolder(folderKey(entry.folder), key)));
        if (gone.patches.length) offerUndo(`Deleted ${folder.detail}`, unsaved); else message = `Deleted ${folder.detail}`;
      } catch (error) { message = entityError = errorText(error); }
    });
  }
  function undoFromExplorer(redo = false, focusExplorer = true) {
    return queued(async () => {
      undoOffer = null;
      try {
        const history = redo ? explorerRedos : explorerEdits;
        const last = history.at(-1);
        if(last?.patches){
          await applyPatches(last.patches,!redo);
          if (last.rename) followRename(redo ? last.rename : { ...last.rename, from: last.rename.to, to: last.rename.from });
          history.pop(); (redo?explorerEdits:explorerRedos).push(last);
          if(!redo && last.key){const node=findNode(checked.outline,last.key);if(node)await select(node,"none");}
          message=redo?"Redone":"Undone";return;
        }
        if (last && last.file !== activeFile) {
          await switchFile(last.file);
          if (last.file !== activeFile) return;
        }
        await tick(); // the editor shows that file's own history
        const matches = last && sameText(text, redo ? last.beforeText : last.afterText);
        const done = redo ? codeEditor?.redo() : codeEditor?.undo();
        if (!done) { message = redo ? "Nothing to redo" : "Nothing to undo"; return; }
        if (matches) { history.pop(); (redo ? explorerEdits : explorerRedos).push(last); }
        message = redo ? "Redone" : "Undone";
        clearTimeout(checkTimer); await recheck();
        const key = matches ? (redo ? last.after : last.key) : "";
        const node = key ? findNode(checked.outline, key) : null;
        if (node) await select(node, "none");
        await tick();
        if (focusExplorer) outlineView?.focusSelection();
      } catch (error) { message = String(error); }
    });
  }

  async function openPath(target: string) {
    if (isPack(target)) { packToOpen = target; return; }
    if (/\.jmx$/i.test(target)) return openJmx(target);
    if (!api || opening) return;
    opening = true;
    try {
      const opened = await api.open(target);
      const setups = await readRunSetups(localStorage, opened.path, () => api!.history(opened.path));
      searchDisk.clear();
      explorerEdits.length = explorerRedos.length = 0;
      if (plan) pendingRecordings.delete(plan);
      navigation = { places: [], index: -1 };
      maximized = quickOpen = false;
      section="design"; lastRun=""; reviewLast=false; plan = path = opened.path;
      runSetups = setups;
      const tests = new Set(opened.checked.tests.map(([id]) => id));
      changeTest(setups.find(row => tests.has(row.test))?.test ?? opened.checked.tests[0]?.[0] ?? "");
      savedProfile = localStorage.getItem("bt-validation-profile:" + opened.path);
      validationChoice = localStorage.getItem("bt-validation-target:" + opened.path) ?? "";
      targetPick = null;
      activeFile = "";
      others = {};
      revision++;
      text = savedText = checkedText = opened.text;
      checked = { ...opened.checked, outline: reconcile([], opened.checked.outline) };
      lastShown = outlineMemory([], checked.outline);
      supportShown = false;
      if (opened.checked.browser?.flows.length) void browserReady(false, null);
      pendingLine = null;
      outlineText = opened.text;
      if (!isPreview) {
        const item = { path: opened.path, name: projectLabel(opened.path, opened.checked.name) };
        recentPlans = [item, ...recentPlans.filter((previous) => previous.path !== item.path)].slice(0, 10);
        storeRecentPlans(recentPlans);
      }
      selected = null;
      flags = [];
      message = "";
      if (!isPreview && base) {
        try { message = await api.enableEditorSupport(base, true); }
        catch (error) { message = `Editor support: ${errorText(error)}`; }
      }
      files = [];
      await refreshFiles();
    } catch (error) {
      message = String(error);
    } finally {
      opening = false;
    }
  }

  async function open() {
    const picked = await api?.pickPlan(defaultDirectory());
    if (picked) await openPath(picked);
  }

  /** Import into the open project, or open a converted project from the start screen. */
  let conversionProgress = $state<ImportUpdate>(["Reading the project", 0, 0]);
  let neoLoadChoice = $state<{ source: string; progress?: [number, number]; available?: number; skipped?: number; error?: string; include: boolean } | null>(null);

  async function openJmx(source: string, neoLoad = false) {
    if (!neoLoad) return convertJmx(source, false);
    if (!api || neoLoadChoice) return;
    neoLoadChoice = { source, include: false };
    const choice = neoLoadChoice;
    try {
      const preview = await api.neoLoadResultsPreview(source, counts => {
        if (neoLoadChoice === choice) choice.progress = counts;
      });
      if (neoLoadChoice === choice) Object.assign(choice, preview);
    } catch (error) {
      if (neoLoadChoice === choice) choice.error = errorText(error);
    }
  }

  function importNeoLoad() {
    if (!neoLoadChoice) return;
    const { source, include } = neoLoadChoice;
    neoLoadChoice = null;
    void convertJmx(source, include);
  }

  async function convertJmx(source: string, results: boolean) {
    if (!api || opening || jmxImport?.phase === "converting") return;
    const manifest = plan ?? undefined;
    const previousTests = new Set(manifest ? checked.tests.map(([id]) => id) : []);
    conversionProgress = ["Preparing the project", 0, 0];
    const converted = await importJmxFile(source, {
      convert: async (file) => {
        opening = true;
        try {
          if (manifest && dirty && !(await save())) throw new Error(message || "The project could not be saved");
          if (manifest && plan !== manifest) throw new Error("The open project changed");
          const attempt = jmxImport;
          return await api!.jmxImport(file, manifest, results, update => {
            if (jmxImport === attempt && opening) conversionProgress = update;
          });
        } finally { opening = false; }
      },
      open: async (project) => {
        conversionProgress = [manifest ? "Refreshing the project" : "Opening the project", 0, 0];
        message = "";
        if (manifest) {
          if (plan !== manifest) throw new Error("The open project changed");
          const fresh = await api!.readFile(manifest);
          if (path === manifest) { changed(fresh); savedText = fresh; }
          else if (others[manifest]) others[manifest] = { text: fresh, saved: fresh };
          searchDisk.clear();
          clearTimeout(checkTimer);
          await recheck();
          await refreshFiles();
          await collapseFlows();
          return;
        }
        await openPath(project);
        // openPath shows its own failures in the status line; here they are the import's.
        if (plan !== project) throw new Error(message || "it could not be read");
        await collapseFlows();
      },
      show: (state) => (jmxImport = state),
    });
    if (converted) {
      await offerStarterRemoval();
      draftError = "";
      const tests = checked.tests.map(([id]) => id).filter(id => !previousTests.has(id));
      jmx = { ...converted, source, tests };
      translations = {};
      jmxOpen = true;
    }
  }

  // After an import: the New Project starter's example flow and default profile, while they are
  // as the starter wrote them, offered for removal (`keep` per item).
  let starterOffer = $state<{ items: { node: TypeScriptNode; keep: boolean }[]; done: () => void } | null>(null);
  async function offerStarterRemoval() {
    if (!plan || !editorProject) return;
    let found: TypeScriptNode[];
    try { found = starterLeftovers(await projectSources(), checked.outline); } catch { return; }
    if (!found.length) return;
    await new Promise<void>((done) => (starterOffer = { items: found.map((node) => ({ node, keep: false })), done }));
  }
  async function answerStarter(remove: boolean) {
    const offer = starterOffer;
    if (!offer) return;
    starterOffer = null;
    const nodes = remove ? offer.items.filter((item) => !item.keep).map((item) => item.node) : [];
    try {
      if (nodes.length) {
        await queued(async () => removeTargets(nodes, await projectSources()));
        offerUndo(`Removed the starter's ${nodes.map((n) => (n.kind === "flow" ? `${n.label} flow` : `${n.label} profile`)).join(" and ")}`, "");
      }
    } catch (error) { message = errorText(error); }
    finally { offer.done(); }
  }

  async function importJmx(kind: "jmx" | "neoload" | "gatling" = "jmx") {
    let picked: string | null | undefined;
    try {
      picked = await (kind === "gatling" ? api?.pickFolder(undefined, "Choose Gatling project") : kind === "neoload" ? api?.pickNeoLoad() : api?.pickJmx());
    } catch (error) {
      jmxImport = { phase: "failed", source: "", error: `The file dialog failed: ${errorText(error)}` };
      return;
    }
    if (picked) await openJmx(picked, kind === "neoload");
  }

  /** After an import the explorer shows every flow collapsed: an import can bring many. */
  async function collapseFlows() {
    await tick();
    outlineView?.collapseFlows();
  }

  /** Goes to the step a report note is about and closes the report. */
  function goToNote(note: ImportNote) {
    const node = noteTarget(checked.outline, note.path);
    if (!node) return;
    jmxOpen = false;
    select(node);
  }

  const agentName = (agent: string) => catalog.find(a => a.id === agent)?.label ?? agent;

  /** Translates the script of a marker with `agent` and puts the code in its place: the file is
   * brought into the editor and changed there, as one step that Undo takes back. The marker
   * must still be as it was when the agent was asked; nothing is saved. */
  async function translateMarker(file: string, script: string, pick: (markers: Marker[]) => Marker | undefined, agent: string): Promise<{ notes: string; seconds: number; agent: string }> {
    if (!api || !plan) throw new Error("Open the project first");
    const project = plan;
    const target = absOf(file);
    const current = file === activeFile ? text : others[target]?.text ?? await api.readFile(target);
    const marker = pick(findMarkers(current).filter((m) => m.script === script));
    if (!marker) throw new Error(`The TODO(bt import) marker of ${script} is not in ${file || nameOf(project)}: translated already, or changed`);
    const job = translationJob(current, marker);
    // The model chosen for this agent in the chat translates too.
    const done = await api.translateScript({ ...job, project, agent, ...choiceArguments(readChoice(localStorage, agent)) });
    if (plan !== project) throw new Error("Another project was opened meanwhile; nothing was written");
    await queued(async () => {
      try {
        if (file !== activeFile) await switchFile(file);
        if (file !== activeFile) throw new Error("Another file was opened meanwhile; nothing was written");
        await showEdit(applyTranslation(text, job, done, done.agent), null);
      } catch (error) {
        throw new Error(`${errorText(error)}\n\n${done.agent}'s reply:\n${done.raw}`);
      }
    });
    markTranslated(script);
    return { notes: done.notes, seconds: done.seconds, agent: done.agent };
  }

  /** The report's first entry still to translate for `script` is translated now. */
  function markTranslated(script: string) {
    const note = jmx?.report.manual?.find((n) => n.status === "todo" && scriptOfNote(n.reason) === script);
    if (note) note.status = "translated";
  }

  /** Report entries an agent can translate: scripts still to translate, not running or done. */
  function translatable(): number[] {
    return (jmx?.report.manual ?? []).flatMap((note, i) => (note.status === "todo" && scriptOfNote(note.reason) && !["running", "done"].includes(translations[i]?.status ?? "") ? [i] : []));
  }

  /** The file of a report entry's marker, as the editor names it: "" for the project file. */
  function noteFile(note: ManualNote): string | null {
    if (note.file) return absOf(note.file) === plan ? "" : note.file;
    return jmx?.module ? fileOf(jmx.module) : "";
  }

  async function translateImportInChat() {
    if (!jmx || !translator || jmx.path !== plan) return;
    const marked = [...new Set(jmx.report.manual.filter((n) => n.status === "todo" && scriptOfNote(n.reason)).map((n) => n.file).filter((f): f is string => !!f))];
    const file = marked.length ? marked.join(", ") : jmx.module ? fileOf(jmx.module) : nameOf(jmx.path);
    if (!file) { message = "The imported flow is outside the open project"; return; }
    const project = jmx.path, agent = translator;
    const prompt = `Translate all remaining JMeter script TODO(bt import) markers in ${marked.length > 1 ? `these files: ${file}` : JSON.stringify(file)} into working BreakTest TypeScript. Read each original script referenced by a marker and apply its behavior at every marked call site, including repeated uses of the same script. Keep the original script files. Leave any marker you cannot translate accurately and explain what it needs. Check the edited project offline and summarize the changes and remaining markers.`;
    jmxOpen = false;
    section = "design";
    chatOpen.design = true;
    await tick();
    if (plan === project && assistant) await assistant.translateImport(project, agent, prompt);
  }

  /** Translates report entries, three at a time. An entry is matched to the markers of its
   * script in the plan file in order, skipping the entries of that script already translated. */
  async function translateEntries(indexes: number[]) {
    if (!jmx || !translator) return;
    const report = jmx.report, agent = translator;
    const queue = indexes.filter((i) => translations[i]?.status !== "running");
    for (const i of queue) translations[i] = { status: "running", message: `Translating with ${agentName(agent)}…` };
    const one = async (i: number) => {
      const note = report.manual[i], script = scriptOfNote(note.reason)!;
      const earlier = report.manual.slice(0, i).filter((n, j) => n.status === "todo" && j !== i && scriptOfNote(n.reason) === script && n.file === note.file).length;
      try {
        const file = noteFile(note);
        if (file === null) throw new Error("The imported flow is outside the open project");
        const done = await translateMarker(file, script, (markers) => markers[earlier] ?? markers[0], agent);
        note.status = "translated";
        translations[i] = { status: "done", message: `Translated by ${done.agent} in ${done.seconds} s — review it in the editor, then save`, notes: done.notes };
      } catch (error) {
        translations[i] = { status: "failed", message: errorText(error) };
      }
    };
    const worker = async () => { for (let i = queue.shift(); i !== undefined; i = queue.shift()) await one(i); };
    await Promise.all([worker(), worker(), worker()]);
    const results = Object.values(translations);
    const failed = results.filter((t) => t.status === "failed").length, done = results.filter((t) => t.status === "done").length;
    message = failed ? `${done} script${done === 1 ? "" : "s"} translated, ${failed} not: see the JMX import report` : `${done} script${done === 1 ? "" : "s"} translated; review the code, then save`;
  }

  /** Translates the marker at a step of the file in the editor (explorer, code, palette). */
  async function translateHere(marker: Marker, agent: string) {
    const file = activeFile, line = marker.line;
    message = `Translating "${marker.name}" with ${agentName(agent)}…`;
    try {
      const done = await translateMarker(file, marker.script, (markers) => markers.find((m) => m.line === line && m.block === marker.block) ?? markers.find((m) => m.block === marker.block), agent);
      message = `Translated "${marker.name}" with ${done.agent} in ${done.seconds} s — review it, then save${done.notes ? `. ${done.notes}` : ""}`;
    } catch (error) {
      message = `"${marker.name}" was not translated`;
      translateFailure = { title: `Could not translate "${marker.name}" (${marker.script})`, error: errorText(error) };
    }
  }

  /** The explorer's actions on a step that a script marker is about: one per marker and agent. */
  function scriptActions(node: OutlineNode): { label: string; run: () => void }[] {
    if (node.kind==="fragment" && node.file!==functionsFile) return [{label:"Move to functions file",run:()=>void queued(async()=>{
      try {
        await editIn(node.file ?? "",node);
        await editEntities(moveFunctionFile(await projectSources(),activeFile,node,nameOf(plan!)),nodeKey(node));
        message="Moved "+node.label+" to "+functionsFile;
      } catch(e){message=errorText(e);}
    })}];
    if (!agents.length || (node.file ?? "") !== activeFile || !["request", "transaction"].includes(node.kind)) return [];
    return findMarkers(text).filter((m) => m.intact && m.targetLine === node.line)
      .flatMap((m) => agents.map((agent) => ({ label: `Translate ${m.element} "${m.name}" with ${agentName(agent)}`, run: () => void translateHere(m, agent) })));
  }
  /** The script markers of the file in the editor, as last checked: for the command palette. */
  const scriptMarkers = $derived(agents.length && checkedText ? findMarkers(checkedText).filter((m) => m.intact) : []);

  /** Saves one file; a file changed on disk since it was read is only replaced after asking. */
  const pendingRecordings = new Map<string, Set<string>>();
  function queueDeletedRecordings(nodes: OutlineNode[]) {
    if (!plan) return false;
    const linked = flatten(nodes).map(({node}) => (node as TypeScriptNode).rec).filter((id): id is string => !!id);
    if (!linked.length) return false;
    const ids = pendingRecordings.get(plan) ?? new Set<string>();
    for (const id of linked) ids.add(id);
    pendingRecordings.set(plan, ids);
    return true;
  }
  async function cleanupSavedRecordings() {
    if (!plan || !api) return;
    const ids = pendingRecordings.get(plan);
    if (!ids?.size) return;
    // Both the saved project and any other open buffers must have released this id.
    const status = await api.recordedStatus(plan, currentBuffers());
    if (status.planErrors) return;
    const candidates = status.orphaned.filter(id => ids.has(id));
    if (candidates.length) {
      const removed = await api.recordedClean(plan, {}, candidates);
      for (const id of removed) ids.delete(id);
    }
  }
  let saveConflict = $state.raw<{ conflict: SaveConflict; answer: (choice: SaveDecision) => void } | null>(null);
  function reviewSave(conflict: SaveConflict): Promise<SaveDecision> {
    if (saveConflict) return Promise.resolve(null);
    return new Promise(resolve => {
      saveConflict = { conflict, answer: choice => { saveConflict = null; resolve(choice); } };
    });
  }

  async function saveFile(file: string): Promise<boolean> {
    const project = plan, backend = api!;
    const buffer = () => file === path ? { text, saved: savedText } : others[file];
    const initial = buffer();
    if (!initial) return false;
    const before = { ...initial };
    const unchanged = () => project === plan && buffer()?.text === before.text && buffer()?.saved === before.saved;
    const result = await saveChecked(file, nameOf(file), before, {
      save: (f, t, expected) => backend.save(f, t, expected),
      read: f => backend.readFile(f, false),
      resolve: async conflict => {
        if (!unchanged()) return null;
        const choice = await reviewSave(conflict);
        return unchanged() ? choice : null;
      },
    });
    const now = buffer();
    const next = result !== null && project === plan && now ? afterSave(before, now, result) : null;
    if (result === null || !next) {
      message = `Save stopped. Review ${nameOf(file)} before trying again.`;
      return false;
    }
    if (file === path) {
      if (text !== next.text) {
        if (!sameText(text, next.text)) codeEditor?.isolateNextChange();
        changed(next.text);
      }
      savedText = next.saved;
    } else {
      others[file] = next;
      if (before.text !== result) projectTextChanged();
    }
    if (before.text !== result) { clearTimeout(checkTimer); await recheck(); }
    return true;
  }

  async function save() {
    if (!api || path === null) return false;
    try {
      const current = path;
      // Text typed while the files were written is saved too: what follows may close the project.
      for (let round = 0; round === 0 || dirty; round++) {
        if (round === 5) { message = "The files kept changing while they were saved. Try again."; return false; }
        for (const [file, other] of Object.entries(others)) {
          if (other.text !== other.saved && !(await saveFile(file))) return false;
        }
        if (path !== current || !(await saveFile(current))) return false;
      }
      await cleanupSavedRecordings();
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
      if (!(await saveFile(path))) return;
      await cleanupSavedRecordings();
      message = `Saved ${fileName}`;
      void refreshFiles();
    } catch (error) { message = String(error); }
  }

  /** File › Save As…: the project saved into another folder, where Studio continues (SaveAs).
   *  A plan in one file has no folder of its own: it is saved under another name. */
  async function saveAs() {
    if (!api || plan === null) return;
    if (running) { message = "Stop the run before saving the project elsewhere"; return; }
    if (isProjectPlan(plan)) { saveAsOpen = true; return; }
    try {
      const target = (await api.pickSavePlan(plan))?.replaceAll("\\", "/");
      if (!target || target === plan) return;
      await api.save(target, path === plan ? text : others[plan]?.text ?? await api.readFile(plan, false));
      await openPath(target);
      if (plan === target) message = `Saved as ${fileName}`;
    } catch (error) { message = String(error); }
  }

  /** After Save As wrote the project: Studio continues in the new folder, on the file and the
   *  section it was on, with what it remembers per project. */
  async function savedAs(saved: ProjectSavedAs, includedResults: boolean) {
    if (plan === null) return;
    const from = plan, config = saved.config.replaceAll("\\", "/");
    const file = activeFile, results = section === "results", at = selected ? nodeKey(selected) : "";
    // Recordings whose requests were deleted without saving: the new project saved that.
    const recordings = pendingRecordings.get(from);
    carryProjectSettings(localStorage, from, config);
    saveAsOpen = false;
    await openPath(config);
    // openPath shows its own failures in the status line.
    if (plan !== config) return;
    if (recordings?.size) { pendingRecordings.set(config, recordings); void cleanupSavedRecordings(); }
    const node = at ? findNode(tree, at) : null;
    if (node) await select(node, "none");
    else if (file) await switchFile(file);
    if (results) section = "results";
    message = `Saved as ${base}`;
    const told = savedAsNotes(saved, includedResults);
    if (told.length) { notesTitle = "Project saved"; notes = told; }
  }

  /** Back to the start screen. Unsaved changes are lost, after a question. */
  async function closeProject() {
    if (!api || plan === null) return;
    if (running) { message = "Stop the run before closing"; return; }
    if (dirty && !(await api.confirm({ title: "Close without saving your changes?", confirm: "Close without saving", danger: true }))) return;
    pendingRecordings.delete(plan);
    section="design"; lastRun=""; selectedTest=""; runTitle=""; description=""; reviewLast=false; plan = path = null;
    activeFile = ""; others = {}; text = savedText = checkedText = outlineText = "";
    lastShown = []; pendingLine = null;
    checked = { name: null, diagnostics: [], outline: [], tests: [] };
    selected = null; removal = null; flags = []; flagSets = []; flagsOpen = false; jmx = null; jmxOpen = false; exportOpen = false; singleFileOpen = false; saveAsOpen = false; files = []; message = "";
  }

  // The application menu (and its shortcuts) run the same actions as the buttons.
  const runMenu = menuDispatcher({
    "enable-editor-support": enableEditorSupport, "new-project": newPlan, "new-single-file": newSingleFilePlan, "open-project": openFolder, "open-plan": open, "close-project": closeProject,
    "import-har": () => (importing = "import"), "import-jmx": () => importJmx(), save: saveCurrent, "save-as": saveAs, "save-all": save, "export-pack": () => { if (plan) exportOpen = true; }, "export-single-file": () => { if (plan) singleFileOpen = true; },
    "studio-settings": openSettings, "find-replace": findInCode, palette: () => (palette = true),
    "toggle-mode": () => (view = view === "code" ? "ui" : "code"), "toggle-chat": () => showChat(true), "next-problem": nextProblem,
    ...Object.fromEntries(themes.map(({value}) => ["theme-" + value, () => theme = value])),
    validate: () => start(true), run: runPressed, stop,
    "correlation-rules": () => (rulesOpen = true), "jmx-report": () => { if (jmx) jmxOpen = true; },
    shortcuts: () => (help = true), license: () => showInfo("license"), support: () => showInfo("support"),
    "recent-clear": () => { recentPlans = []; storeRecentPlans(recentPlans); },
  });
  function menuAction(id: string) {
    if (id === "start-validation") { void start(true); return; }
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

  function runPressed() { if (plan) openRun(); }

  /** Validate runs every flow once, in the validation window; a load run runs `test`. */
  let starting = false;
  /** `supportChecked`: browser support was looked at already (the notice's Run anyway). `chat`:
   * a validation the chat asked for, of its target with its options for this run only (the
   * user's choices stay as they are); a lack of browser support is said to the chat, not by the
   * notice. Resolves to why nothing started, or "". */
  async function start(validate: boolean, test: string | null = null, supportChecked = false, chat: ChatRun | null = null): Promise<string> {
    if (generators.busy) return "A distributed run is in progress";
    if (validate) openValidation(!chat);
    if (!api || path === null) return "No project is open in Studio";
    if (running) return runMode === "validate" ? "A validation is already running in Studio: wait for it, or stop it" : "A load test is running in Studio";
    if (starting) return "Studio is starting a run";
    if (!validate && !test) { runPressed(); return ""; }
    // Why nothing starts is said where the user is looking: in the validation window too.
    if (errors.length) {
      message = errorsNotice(errors.length);
      if (validate) { noticeOfErrors = true; dispatch({ type: "patch", fields: { notice: message } }); }
      return `${message}: the project has errors (plan_check lists them)`;
    }
    if (!validate && section==="run" && test && test===selectedRunTest && !chat && generators.enabled) {
      if (!generators.ready) return "Check generator selection and flow assignments";
      if(dirty && !(await save()))return "Save the project before starting a distributed test";
      if (errors.length) return message = errorsNotice(errors.length);
      closeValidation();
      await generators.start(runTitle.trim()||test,description);
      return generators.error;
    }
    const target = chat?.target ?? validationTarget;
    const profile = validate && !chat ? validationSelection.profile : "";
    // A validation without a browser flow runs without the browser options chosen for those.
    const options = validate ? runOptions(chat?.options ?? validation.options, validationBrowser(checked.browser, target)) : chat?.options ?? validation.options;
    if (!supportChecked && usesBrowser(checked.browser, { validate, target, test })) {
      starting = true;
      if (chat) {
        const missing = await chatBrowserMissing(options.headed).finally(() => { starting = false; });
        if (missing) return missing;
      } else {
        const ready = await browserReady(validate && options.headed, { validate, test }).finally(() => { starting = false; });
        if (!ready) {
          const notice = support.need === "chromium" ? "Show browser needs full Chromium: install it from the Browser support notice in Studio's main window, or turn Show browser off" : "Browser support is not installed: install it from the Browser support notice in Studio's main window";
          if (validate) dispatch({ type: "patch", fields: { notice } });
          return notice;
        }
      }
    }
    starting = true;
    try {
      if (dirty && !(await save())) { if (validate) dispatch({ type: "patch", fields: { notice: "The plan could not be saved" } }); return `The plan could not be saved${message ? ` (${message})` : ""}, so the ${validate ? "validation" : "load test"} did not start`; } // the engine reads the file
      // Resolving a save conflict can change the project after the initial check.
      if (errors.length) {
        message = errorsNotice(errors.length);
        if (validate) dispatch({ type: "patch", fields: { notice: message } });
        return message;
      }
      if (validate && plan && !chat) {
        validationChoice = target;
        localStorage.setItem("bt-validation-target:" + plan, target);
      }
      agentRun = false;
      runPausedAt = undefined;
      runMode = validate ? "validate" : "run";
      running = true;
      stopping = false;
      forceStopping = false;
      engineInfo = "";
    } finally { starting = false; }
    if (validate) {
      eventQueue = [];
      dispatch({ type: "reset", phase: "Starting standalone engine…", agent: false, profile, viewport: viewportArgument(options) ?? "", network: networkArgument(options) ?? "" });
    } else {
      localStartup="engine";
      baselineKey = plan && test ? historyKey(plan, test) : "";
      section = "run"; lastRun = runTitle.trim() || test || ""; reviewLast=false; closeValidation();

      clearRun();
    }
    appendRunLog(validate ? "[info] Starting validation" : `[info] Starting load test ${test}`);
    const runProject = plan!;
    const setup = { test: test ?? "", name: runTitle.trim() || test || "", description };
    const previousSetups = runSetups;
    try {
      await api.start(runProject, validate ? null : test, validate, validate ? onErrorPolicy(options) : null, validate && options.thinkTime, validate && !["all-sequential","all-parallel"].includes(target) ? target : null, validate && target === "all-parallel", {runName:setup.name,description:setup.description,profile:profile || null}, validate && options.headed, validate ? viewportArgument(options) : null, validate && !!options.filmstrip, validate ? networkArgument(options) : null);
      if (!validate) {
        const latest = rememberRunSetup(localStorage, runProject, previousSetups, setup);
        if (plan === runProject) {
          runSetups = latest;
          changeTest(setup.test);
        }
      }
    } catch (error) {
      running = false;
      appendRunLog(`[error] ${error}`);
      if (validate) {
        flushValidation();
        dispatch({ type: "exit", code: 1 });
      } else exitCode = 1;
      return `The engine did not start: ${String(error).replace(/^Error: /, "")}`;
    }
    return "";
  }

  /** Empties the dashboard for another run. */
  function clearRun() {
    cancelPoints(); savedScatter.select(null,null); savedRun=null; liveRunId=null; metricClock=null; workload=undefined; runStartMs=Date.now(); runPrecision=undefined; rawPoints=new Map(); runErrors=[]; errorHistory=null; ticks = [];
    summary = null;
    logs = [];
    exitCode = undefined;
  }

  async function stop() {
    if (generators.busy) {
      if(!generators.stopping) await generators.send({type:"stop"});
      return;
    }
    if (!running || forceStopping) return;
    const force = stopping && runMode === "run";
    if (stopping && !force) return;
    if (force) forceStopping = true;
    stopping = true;
    try {
      if (agentRun && path) {
        await Promise.all(catalog.map(({id: agent}) => invoke("agent_stop", {path: plan, agent})));
        running = false;
        dispatch({ type: "patch", fields: { running: false, phase: "Validation stopped with chat" } });
      } else await api?.stop(force);
      if (validation.running) dispatch({ type: "patch", fields: { stopping: true } });
    }
    catch (error) {
      forceStopping = false;
      stopping = force;
      appendRunLog(`[error] ${error}`);
    }
  }

  let newProjectOpen = $state(false);
  let newProjectName = $state("");
  let newProjectParent = $state("");
  let newProjectError = $state("");
  let creatingProject = $state(false);

  function newPlan() {
    if (!api || opening || newProjectOpen) return;
    newProjectName = "";
    newProjectParent = defaultDirectory() ?? "";
    newProjectError = "";
    newProjectOpen = true;
  }

  async function chooseProjectParent() {
    try {
      const picked = await api?.pickFolder(newProjectParent || defaultDirectory(), "Choose a parent folder");
      if (picked) {
        newProjectParent = picked;
        newProjectError = "";
      }
    } catch (error) { newProjectError = errorText(error); }
  }

  async function createProject() {
    if (!api || creatingProject || !newProjectName.trim() || !newProjectParent) return;
    creatingProject = true;
    newProjectError = "";
    try {
      if (dirty && !(await save())) { newProjectError = message || "Could not save the current project."; return; }
      const manifest = (await api.createProject(newProjectParent, newProjectName.trim())).replaceAll("\\", "/");
      newProjectOpen = false;
      await openPath(manifest);
      if (plan === manifest) {
        await enableEditorSupport();
        importing = "new-project";
      }
    } catch (error) { newProjectError = errorText(error); }
    finally { creatingProject = false; }
  }

  async function enableEditorSupport(directory = base) {
    if (!api || !directory) return;
    try {
      message = await api.enableEditorSupport(directory);
      await refreshFiles();
    } catch (error) {
      message = `Editor support: ${errorText(error)}`;
    }
  }

  /** A plan in one TypeScript file, without a project folder. */
  async function newSingleFilePlan() {
    if (!api) return;
    if (dirty && !(await save())) return;
    try {
      const target = await api.pickSavePlan(defaultDirectory() ? defaultDirectory() + "/untitled.ts" : "untitled.ts");
      if (!target) return;
      await api.save(target, newSingleFileProject("New test"));
      await openPath(target);
    } catch (error) { message = String(error); }
  }

  /** File › Open Project…: a project folder, or a packed project (.btz) to unpack and open. */
  async function openFolder() {
    const picked = await api?.pickProject(defaultDirectory());
    if (picked) await openPath(picked);
  }

  /** A request, pause, transaction or parallel in a TypeScript flow: before or after a step, or
   * at the end of a container. A step that is no container takes it after itself. */
  function addTypeScript(target: OutlineNode, kind: string, placement: Placement) {
    return queued(async () => {
      try {
        await editIn(target.file ?? "", target);
        const added = addTypeScriptStep(text, outlineText!, target, kind, placement === "inside" && !isMatchKind(kind) && !tsContainer(target) ? "after" : placement);
        await showStep(added,target,added.kind);
        message = `Added ${isMatchKind(kind) ? matchLabels[kind] : kind === "think" ? "pause" : kind}`;
      } catch (error) { message = String(error instanceof Error ? error.message : error); }
    });
  }

  /** Calls one of the project's functions from where the explorer's menu was opened: at the end
   *  of a flow or a container, or after a step; the function is imported where it is called. */
  function addFunction(target: OutlineNode, fn: OutlineNode) {
    return queued(async () => {
      try {
        if (target.path[0] !== "@ts") throw new Error("Select a flow or a step to add to.");
        const file = target.file ?? "", from = fn.file ?? "";
        await editIn(file, target);
        // The function's own file as Studio holds it: the flow's when it is the same.
        const source = from === file ? text : (await projectSources())[from];
        if (source === undefined) throw new Error(`${from} is not in the project any more. Refresh the outline.`);
        const added = addFunctionCall(text, outlineText!, target, tsContainer(target) ? "inside" : "after", { name: fn.label, file: from, source }, file);
        await showStep(added, target, added.kind);
        message = `Added a call of ${fn.label}`;
      } catch (error) { message = String(error instanceof Error ? error.message : error); }
    });
  }

  /** Adds a step from the explorer: only steps of a TypeScript flow take one. */
  function addProfileCsv(node: OutlineNode) {
    return queued(async () => {
      try {
        const chosen = await api?.chooseDataFile();
        if (!chosen) return;
        if (!/\.csv$/i.test(chosen.name)) throw new Error("Choose a CSV file.");
        await editIn(node.file ?? "", node);
        const model = formModel(text, node);
        if (model?.kind !== "profile") throw new Error("This profile must be edited in Code view.");
        await refreshFiles();
        const file = freeName(projectFileList, "data", chosen.name.split(/[\\/]/).at(-1)!);
        const after = applyForm(text, text, node, addProfileFile(model.data, model.path, file));
        await editEntities([{ file, before: null, after: chosen.text }, { file: activeFile, before: text, after }], nodeKey(node));
      } catch (error) { message = String(error); }
    });
  }
  function add(target: OutlineNode | null, kind: string, placement: Placement) {
    if (target?.path[0] === "@ts") return addTypeScript(target, kind, placement);
    message = "Select a flow or a step to add to.";
  }

  /** Puts another file of the project in the editor; unsaved text of the current one is kept. */
  let switchSeq = 0;
  async function switchFile(file: string, selection?: number) {
    if (!api || file === activeFile || plan === null) return;
    const target = absOf(file);
    // Two switches at once (quick selections in different files): only the last one applies,
    // whichever read finishes first. Callers see that `activeFile` is not theirs.
    const seq = ++switchSeq;
    // Unsaved text is kept; a file without changes is read again, as it may have changed on disk.
    const kept = others[target] && others[target].text !== others[target].saved ? others[target] : undefined;
    const next = kept ? kept.text : await api.readFile(target);
    if (seq !== switchSeq || (selection !== undefined && selection !== selectSeq)) return;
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
      if (outlineCurrent() && nodes.some((node) => node && node.kind !== "file" && (findNode(checked.outline, nodeKey(node)) as TypeScriptNode|undefined)?.source?.revision !== (node as TypeScriptNode).source?.revision)) throw new Error("The outline changed. Select the item again.");
    }
    if (!outlineCurrent()) throw new Error("Wait for the outline to finish updating.");
  }

  function toggleStep(node:OutlineNode){
    return queued(async()=>{
      try {
        await editIn(node.file??"",node);
        await showStep(toggleTypeScriptStep(text,outlineText!,node),node,node.kind);
      } catch(error){message=String(error);}
    });
  }
  function move(source: OutlineNode, target: OutlineNode, placement: Placement) {
    return queued(async () => {
      try {
        if ((source.file ?? "") !== (target.file ?? "")) throw new Error("Items move within their own file.");
        await editIn(source.file ?? "", source, target);
        const moved = moveTypeScriptStep(text, outlineText!, source, target, placement);
        if (moved.text !== text) await showStep(moved,source,source.kind);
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
      if (status.planErrors) { message = status.uncertain?.length ? `${status.uncertain.length} request${status.uncertain.length === 1 ? " has" : "s have"} an id that cannot be read from the code: ${status.uncertain[0]}` : "Fix the project's errors before removing recordings"; return; }
      const count = status.orphaned.length;
      if (!count) { message = "No orphaned recordings"; return; }
      if (!(await api.confirm(unusedRecordingsQuestion(count)))) return;
      message = `Removed ${(await api.recordedClean(plan, currentBuffers())).length} orphaned recording(s)`;
    } catch (error) { message = String(error); }
  }

  /** Copies a step in place; the copy's requests do not share the original's recordings. */
  function duplicateItem(node: OutlineNode) {
    return queued(async () => {
      try {
        await editIn(node.file ?? "", node);
        if (node.kind === "test" || node.kind === "flow") {
          const current = checked.outline.find(n => n.kind === node.kind && n.file === node.file &&
            (node.kind === "flow" ? n.detail === node.detail : n.label === node.label));
          if (!current) throw new Error("Select the item again.");
          const copy = duplicateEntity({[activeFile]:text}, checked.outline, current);
          await editEntities(copy.patches,nodeKey(node));
          const added = checked.outline.find(n => n.kind === node.kind && n.label === copy.label);
          if (added) await select(added,"scroll");
          message = `Duplicated ${node.label}`;
          return;
        }
        const ids = flatten(checked.outline).map(({node}) => (node as TypeScriptNode).rec).filter((id): id is string => !!id);
        const copied = node.kind === "profile" ? duplicateTypeScriptProfile(text, outlineText!, node) : duplicateTypeScriptStep(text, outlineText!, node, ids);
        await showStep(copied,node,node.kind);
        message = `Duplicated ${node.label}`;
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
  async function deleteProjectEntries(nodes: OutlineNode[]) {
    if (!api || !plan) return;
    const project = plan, root = base;
    const directories = new Set(nodes.filter(n => n.kind === "folder").map(n => n.file));
    const targets = nodes.filter(n => {
      const parts = n.file!.split("/");
      return !parts.some((_, i) => i > 0 && directories.has(parts.slice(0, i).join("/")));
    });
    if (targets.some(n => absOf(n.file!) === project)) throw new Error("The open project manifest cannot be deleted.");
    const paths = targets.map(n => n.file + (n.kind === "folder" ? "/" : ""));
    // Files open in the editor close with them: their unsaved edits are lost too.
    const open = [...Object.entries(others).filter(([, o]) => o.text !== o.saved).map(([file]) => file), ...(path && text !== savedText ? [path] : [])];
    const unsaved = open.flatMap(file => { const relative = fileOf(file); return relative && targets.some(n => renamedPath(relative, n.file!, n.file!) !== null) ? [relative] : []; });
    if (!await api.confirm(deleteEntriesQuestion(paths, directories.size > 0, unsaved)) || plan !== project) return;
    const removed: string[] = [];
    try {
      ++selectSeq;
      ++switchSeq;
      for (const node of targets) {
        if (plan !== project) break;
        const target = absOf(node.file!), directory = node.kind === "folder";
        const normalize = /^[A-Za-z]:[\\/]|^[\\/]{2}/.test(root)
          ? (file: string) => file.replaceAll("\\", "/")
          : (file: string) => file;
        const targetPath = normalize(target);
        const matches = (file: string) => {
          const entry = normalize(file);
          return entry === targetPath || (directory && entry.startsWith(targetPath + "/"));
        };
        if (path && matches(path)) {
          await switchFile("");
          if (plan !== project || path !== project) throw new Error("The active file changed. Select the entries again.");
        }
        await api.deleteFile(target, {root, manifest: project, directory});
        removed.push(node.file!);
        if (plan !== project) break;
        for (const file of Object.keys(others)) if (matches(file)) delete others[file];
        selected = null;
        outlineSelected = null;
      }
    } catch (error) {
      throw new Error((removed.length ? "Deleted " + removed.length + " entries before the error. " : "") + errorText(error));
    } finally {
      if (plan === project) {
        searchDisk.clear();
        await refreshFiles();
        clearTimeout(checkTimer);
        await recheck();
        historyRevision++;
      }
    }
    if (plan === project) message = "Deleted " + (removed.length === 1 ? removed[0] : removed.length + " entries");
  }
  async function removeNow(node: OutlineNode) {
    if (!api) return;
    try {
      if(["test","profile","flow","headerProfile"].includes(node.kind)){
        const sources = await projectSources();
        if (node.kind === "flow") {
          const {patches,removedTests,updatedTests} = planFlowDeletion(sources,node);
          const impact = [
            updatedTests.length && "Remove this flow from: " + updatedTests.join(", "),
            removedTests.length && "Delete tests that would have no flows: " + removedTests.join(", ")
          ].filter(Boolean);
          if (impact.length && !(await api.confirm({ title: `Delete flow ${node.label}?`, details: impact as string[], confirm: "Delete", danger: true }))) return;
          await editEntities(patches,nodeKey(node));
        } else await editEntities(deleteEntity(sources,node),nodeKey(node));
        offerUndo("Removed "+node.label,"");return;
      }
      if (node.path[0] === "@file" || node.kind === "file" || (node.file && !node.path.length)) {
        await deleteProjectEntries([node]);
        return;
      }
      await editIn(node.file ?? "", node);
      const removed = removeTypeScriptStep(text, outlineText!, node);
      await showStep(removed,node);
      offerUndo(`Removed ${node.label}`, queueDeletedRecordings([node]) ? " · Unused recording will be removed on save" : await orphanNote());
    } catch (error) { message = String(error); entityError=message; }
  }

  /** Moves a transaction of a TypeScript flow into a function of its own. */
  function extractItem(node: OutlineNode) {
    return queued(async () => {
      try {
        await editIn(node.file ?? "", node);
        const file=activeFile, before=text;
        const sources=file===functionsFile ? {} : await projectSources();
        const extracted = extractTypeScriptTransaction(text, outlineText!, node, sources[functionsFile]);
        if(file===functionsFile) await showEdit(extracted.text,null,undefined,nodeKey(node));
        else {
          const fragment=typescriptOutline(extracted.text,file).outline.find(n=>n.kind==="fragment" && n.label===extracted.name)!;
          const patches=moveFunctionFile({...sources,[file]:extracted.text},file,fragment,nameOf(plan!));
          for(const patch of patches) if(patch.file===file) patch.before=before;
          await editEntities(patches,nodeKey(node));
        }
        message = `Extracted ${node.label} to ${functionsFile}`;
      } catch (error) { message = String(error instanceof Error ? error.message : error); }
    });
  }

  async function makeDefaultProfile(node: OutlineNode) {
    try {
      await editIn(node.file ?? "", node);
      await queued(async () => {
        await showEdit(setDefaultTypeScriptProfile(text, outlineText!, node), null, undefined, nodeKey(node));
        clearTimeout(checkTimer); await recheck();
      });
      message = `${node.label} is the default profile`;
    } catch (error) { message = String(error); }
  }

  /** Scrolls the code editor to `node`, once its line is known: an explorer edit's tree has the
   * lines of before the edit until its check returns. `focus` puts the cursor in the editor. */
  let pendingLine: { key: string; focus: boolean } | null = null;
  function cancelExplorerReveal() {
    ++selectSeq;
    pendingLine = null;
  }
  function queueReveal(node: OutlineNode, focus: boolean) {
    const seq = selectSeq;
    queueMicrotask(() => {
      if (seq === selectSeq && view === "code" && (node.file ?? "") === activeFile)
        codeEditor?.goToLine(node.line, focus);
    });
  }
  function revealNode(node: OutlineNode, focus = true) {
    if (checkedText === text) { pendingLine = null; queueReveal(node, focus); }
    else { pendingLine = { key: nodeKey(node), focus }; clearTimeout(checkTimer); checkTimer = setTimeout(recheck, 0); }
  }

  /** `reveal`: in Code-mode scroll the editor to it, with the cursor (`"focus"`) or without
   * (`"scroll"`: stepping from a panel keeps the keyboard there), or not at all (`"none"`). */
  /** The latest selection: one that finishes after a later one (its file read slower) is dropped. */
  let selectSeq = 0;
  function select(node: OutlineNode, reveal: "focus" | "scroll" | "none" = "focus") {
    return asOneVisit(() => selectNow(node, reveal));
  }
  async function selectNow(node: OutlineNode, reveal: "focus" | "scroll" | "none") {
    if (node.kind === "result" || node.kind === "folder" || node.kind === "sharedGroup") return;
    const seq = ++selectSeq;
    pendingLine = null;
    // A file opens as text, like in an IDE; the plan file itself is the plan.
    if (node.kind === "file") {
      const file = absOf(node.file!) === plan ? "" : node.file!;
      // A file too large for the editor shows its first lines. One already in the editor, or
      // changed there, stays there.
      const kept = others[absOf(file)];
      if (Number(node.detail) > EDIT_AT_ONCE && file !== activeFile && !(kept && kept.text !== kept.saved)) {
        try {
          const start = performance.now();
          const head = await readHead(api!, absOf(file), PREVIEW_BYTES);
          measure("file-preview", start);
          if (seq !== selectSeq) return;
          filePreview = { ...head, file };
        } catch (error) { message = String(error); return; }
        selected = node;
        return;
      }
      try { await switchFile(file, seq); } catch (error) { message = String(error); return; }
      if (seq !== selectSeq) return;
      filePreview = null;
      selected = node;
      return;
    }
    filePreview = null;
    if ((node.file ?? "") !== activeFile) {
      try { await switchFile(node.file ?? "", seq); } catch (error) { message = String(error); return; }
      if (seq !== selectSeq || (node.file ?? "") !== activeFile) return;
    }
    selected = node;
    if (view === "code" && reveal !== "none") revealNode(node, reveal === "focus");
  }

  let allowanceSteps = $state.raw<Command[] | null>(null);
  async function addValidationAllowance(command: Extract<ValidationCommand, { type: "allowBrowserError" }>) {
    const row = command.list === "samples" ? validation.samples[command.index] : validation.console?.[command.index];
    if (command.run !== validation.run || !row || "flow" in row) return;
    if (row.type === "sample" ? !row.resourceType || row.kind !== "request" : row.source !== "network") return;
    if (!row.url || !/^https?:\/\//i.test(row.url)) throw new Error("This request has no HTTP URL to allow.");
    // The domain or path of the request as a URL pattern (browser.block's language), else the exact URL.
    const pattern = command.match === "domain" || command.match === "path" ? blockPattern(row.url, command.match) : row.url;
    if (!pattern) throw new Error("This request has no HTTP URL to allow.");
    const url = row.url, rule: string = pattern, status = command.match === "status" && row.type === "sample" ? row.status : undefined;
    if (status !== undefined && (status < 400 || status > 599)) return;
    const flow = validationFlows.find(f => f.detail === row.flowId);
    const origin = row.type === "sample" ? row.ruleSource : validation.samples.find((s): s is Sample =>
      !("flow" in s) && !!s.ruleSource && !!row.transactionId && s.transactionId === row.transactionId && s.flowId === row.flowId && s.url === url)?.ruleSource;
    const file = origin?.[1] === nameOf(plan ?? "") ? "" : origin?.[1] ?? flow?.file;
    if (file === undefined || (file && !projectFileList.includes(file))) throw new Error("The request's flow file is unavailable.");
    const project = plan;
    if (file !== activeFile) await switchFile(file);
    if (project !== plan || file !== activeFile || command.run !== validation.run) throw new Error(PLAN_CHANGED);
    const expected = text;
    const apply = async (target: OutlineNode) => {
      if (project !== plan || file !== activeFile || expected !== text) throw new Error(PLAN_CHANGED);
      const next = insertBrowserAllowance(text, target, rule, status);
      const notice = next === text ? "This rule already appears before the step." : `Added a browser error allowance for ${rule} before ${target.label}.`;
      if (next !== text) await showEdit(next, null);
      dispatch({ type: "patch", fields: { notice } });
      message = notice;
    };
    const exact = origin && await locateTypeScriptCall(expected, origin);
    if (exact && (exact.kind === "transaction" || exact.kind === "code")) { await apply(exact); return; }
    const outline = typescriptOutline(expected, file).outline;
    const localFlow = outline.find(n => n.kind === "flow" && n.detail === row.flowId?.split("#").at(-1));
    const steps = flatten(localFlow ? localFlow.children : outline.flatMap(n => n.children))
      .filter(({node}) => !node.disabled && node.kind !== "group");
    const owners = steps.filter(({node}) => node.kind === "transaction" && (node as TypeScriptNode).sampleName === row.transaction);
    if (localFlow && !validation.stale && owners.length === 1) { await apply(owners[0].node); return; }
    if (!steps.length) throw new Error("No editable steps in the request's flow.");
    // Unowned browser requests can come from timers or page code between steps.
    allowanceSteps = steps.map(({node, trail}) => ({
      id: node.path.join("/"), title: node.label, hint: `${trail} · line ${node.line}`,
      run: () => { void apply(node).catch(error => { message = String(error); }); },
    }));
    if (validationDetached) await focusMainWindow(); else closeValidation();
  }

  /** Adds the request's domain or path to the `browser.block` list its flow validates with: the
   * flow's own `overrides.browser.block` when it has one (it replaces the profile's), else the
   * list of the flow's validation profile in the project configuration. */
  async function addValidationBlock(command: Extract<ValidationCommand, { type: "blockBrowserRequest" }>) {
    const row = command.list === "samples" ? validation.samples[command.index] : validation.console?.[command.index];
    if (command.run !== validation.run || !row || "flow" in row) return;
    if (row.type === "sample" ? !row.resourceType || row.kind !== "request" : row.source !== "network") return;
    const pattern = row.url ? blockPattern(row.url, command.scope) : null;
    if (!pattern) throw new Error("This request has no HTTP URL to block.");
    const project = plan;
    if (!project) return;
    const flow = validationFlows.find(f => f.detail === row.flowId);
    const origin = row.type === "sample" ? row.ruleSource : undefined;
    const file = origin?.[1] === nameOf(project) ? "" : origin?.[1] ?? flow?.file;
    if (file === undefined || (file && !projectFileList.includes(file))) throw new Error("The request's flow file is unavailable.");
    const still = (want: string) => {
      if (project !== plan || want !== activeFile || command.run !== validation.run) throw new Error(PLAN_CHANGED);
    };
    if (file !== activeFile) await switchFile(file);
    still(file);
    const settings = flowBlockSettings(text, file, row.flowId);
    if (settings.overrides && settings.node) {
      const next = addBrowserBlock(text, settings.node, pattern, { config: configText });
      const notice = next === text ? `The flow's browser.block already has ${pattern}.` : `Added ${pattern} to the flow's browser.block.`;
      if (next !== text) await showEdit(next, null);
      dispatch({ type: "patch", fields: { notice } });
      message = notice;
      return;
    }
    if (activeFile) await switchFile("");
    still("");
    const selectedProfile = validation.runProfile || settings.profile;
    const profile = validationProfile(text, selectedProfile);
    if (!profile) throw new Error(selectedProfile ? `The profile ${selectedProfile} is not in the project configuration.` : "The project has no default profile to add the block pattern to.");
    const next = addBrowserBlock(text, profile, pattern, { config: text });
    const notice = next === text ? `Profile ${profile.label}'s browser.block already has ${pattern}.` : `Added ${pattern} to profile ${profile.label}'s browser.block.`;
    if (next !== text) await showEdit(next, null);
    dispatch({ type: "patch", fields: { notice } });
    message = notice;
  }

  const navigateSample = (sample: Sample) => asOneVisit(() => goToSample(sample));
  async function goToSample(sample: Sample) {
    const at = actionAt(sample);
    if (at) {
      const seq = ++selectSeq;
      pendingLine = null;
      try {
        await switchFile(at.file, seq);
        if (seq !== selectSeq || activeFile !== at.file) return;
        const original = actionFiles.get(at.file);
        if (original && original !== text && actionCall(original, at.line, at.method) !== actionCall(text, at.line, at.method)) {
          message = "The action moved or changed. Validate again to update its location.";
          return;
        }
        filePreview = null;
        selected = flatten(fileTree).find(({node}) => node.kind === "file" && node.file === sample.sourcePath?.[1])?.node ?? null;
        section = "design";
        view = "code";
        await tick();
        if (seq === selectSeq) codeEditor?.goToLine(at.line);
      } catch (error) { message = String(error); }
      return;
    }
    if (sample.sourcePath?.[0] !== "@ts") return;
    try {
      const file = sample.sourcePath[1] === plan?.split(/[\\/]/).at(-1) ? "" : sample.sourcePath[1];
      if (file !== activeFile) await switchFile(file);
      const node = await locateTypeScriptCall(text, sample.sourcePath);
      if (!node) { message = "The source changed since this run; validate again."; return; }
      await select({ ...node, file });
    } catch (error) { message = String(error); }
  }

  /** An edit asked for by the results (an assertion or extractor from a response, or showing
   * a request's tab): the request's file comes into the editor and the edit goes in as a form
   * edit does, so undo works. */
  const editRequest = (edit: RequestEdit) => asOneVisit(() => applyRequestEdit(edit));
  async function applyRequestEdit(edit: RequestEdit): Promise<RequestEditResult> {
    const target = edit.target;
    try {
      // The plan's files are found through the outline: it must be that of the text.
      for (let tries = 0; tries < 5 && !outlineCurrent(); tries++) { clearTimeout(checkTimer); await recheck(); }
      if (!outlineCurrent()) return { ok: false, message: "Wait for the outline to finish updating." };
      if (!("sourcePath" in target) || target.sourcePath[0] !== "@ts") return { ok: false, message: PLAN_CHANGED };
      const file = target.sourcePath[1] === plan?.split(/[\\/]/).at(-1) ? "" : target.sourcePath[1];
      if (file !== activeFile) await switchFile(file);
      const request = await locateTypeScriptCall(text, target.sourcePath);
      if (!request) return { ok: false, message: PLAN_CHANGED };
      if (edit.add) {
        const result = addTypeScriptResponseRule(text, text, request, edit.add);
        await showEdit(result.text,null,request,nodeKey(request));
        if (edit.add.kind === "extract" && result.name) reviewExtractor(request, result.name, edit.add.matcher ?? "");
        return { ok: true, message: result.message };
      }
      await select({ ...request, file }); view = "ui";
      if (edit.show) showRequestTab(edit.show);
      return { ok: true, message: "Selected request" };
    } catch (error) { return { ok: false, message: error instanceof Error ? error.message : String(error) }; }
  }

  // The elements each pattern flag matches, again whenever the plan's outline changes.
  // Recording IDs are scoped to the current project snapshot. Keep a bounded cache while typing.
  const flagRecordingCache = $derived.by(() => {
    tree; plan;
    return { records: new Map<string, FlagRecording>(), size: 0 };
  });
  let flagSearching = $state(false);
  let flagRound = 0;
  $effect(() => {
    const sets = $state.snapshot(flagSets) as FlagSet[];
    const outline = tree;
    const project = plan, backend = api, cache = flagRecordingCache;
    const round = ++flagRound;
    flagSearching = sets.some(set => set.query.trim());
    const timer = setTimeout(async () => {
      if (round !== flagRound) return;
      const next: Record<number, { keys: string[]; error?: string }> = {};
      let indexed: ReturnType<typeof indexSource>[] | undefined;
      const nodes = flatten(outline).map(entry => entry.node);
      const recorded = new Map<string, string[]>();
      const scans: {set: FlagSet; re: RegExp; keys: Set<string>}[] = [];
      for (const set of sets) {
        try {
          const keys = new Set<string>();
          next[set.id] = {keys: []};
          if (!set.query.trim()) continue;
          if (set.mode === "types" || set.sources.includes("names"))
            for (const key of flagKeys(set, outline)) keys.add(key);
          if (set.mode !== "types") {
            const re = pattern(set);
            const scopes = set.sources.filter(scope => scope !== "names").filter(scope => !isRecordedField(scope));
            if (scopes.length) {
              indexed ??= Object.entries(await searchSources(false)).map(([file, source]) => indexSource(source,file,"flag"));
              for (const index of indexed) {
                const matches = search(index,{scope:scopes, term:set.query, exact:set.caseSensitive, word:set.wholeWord, regex:set.regex});
                const spans = nodes.filter((n): n is TypeScriptNode => (n.file ?? "") === index.file && "source" in n && !n.path.includes("@caller"))
                  .sort((a,b)=>(a.source.end-a.source.start)-(b.source.end-b.source.start));
                for (const match of matches) {
                  const node = spans.find(n=>n.source.start<=match.from && n.source.end>=match.to);
                  if (node) keys.add(nodeKey(node));
                }
              }
            }
            if (set.sources.some(isRecordedField)) scans.push({set,re,keys});
          }
          next[set.id].keys = nodes.map(nodeKey).filter(key=>keys.has(key));
        } catch (error) { next[set.id] = { keys: [], error: error instanceof Error ? error.message : String(error) }; }
      }
      if (project && backend && scans.length) {
        for (const node of nodes) {
          if (!("rec" in node) || typeof node.rec !== "string" || !node.rec || node.path.includes("@caller")) continue;
          const keys = recorded.get(node.rec) ?? [];
          keys.push(nodeKey(node));
          recorded.set(node.rec, keys);
        }
        const entries = [...recorded];
        let unavailable = 0;
        for (let i=0; i<entries.length; i+=8) {
          if (round !== flagRound) return;
          await Promise.all(entries.slice(i,i+8).map(async ([id,keys]) => {
            try {
              let record = cache.records.get(id);
              if (!record) {
                const {request,response} = await backend.recordedRead(project,id);
                record = {request,response};
                const size = 512 + [record.request,record.response].reduce((n,side) =>
                  n + 2*((side.body?.text?.length ?? 0) + side.headers.join("").length),0);
                if (!cache.records.has(id) && cache.size + size <= 32*1024*1024) {
                  cache.records.set(id,record);
                  cache.size += size;
                }
              }
              for (const scan of scans)
                if (matchesRecording(record,scan.set.sources.filter(isRecordedField),scan.re))
                  for (const key of keys) scan.keys.add(key);
            } catch { unavailable++; }
          }));
        }
        for (const {set,keys} of scans) {
          next[set.id].keys = nodes.map(nodeKey).filter(key=>keys.has(key));
          if (unavailable) next[set.id].error = `${unavailable} recording(s) could not be read.`;
        }
      }
      if (round === flagRound) { flagResults = next; flagSearching = false; }
    }, 120);
    return () => {++flagRound;clearTimeout(timer);};
  });
  const flagMarksByKey = $derived(flagMarks(tree, [
    ...flagSets.filter((set) => set.query.trim()).map((set) => ({ color: "var(--flag-amber)", keys: flagResults[set.id]?.keys ?? [] })),
    { color: "var(--flag-amber)", keys: flags },
  ]));
  const flagCount = $derived(Object.values(flagMarksByKey).filter((mark) => mark.colors.length).length);
  async function removeTargets(targets:TypeScriptNode[],before:Record<string,string>){
    const after={...before};
    if(targets.some(n=>!n.source || n.path.includes("@caller"))) throw new Error("Select the elements in their defining TypeScript file.");
    const revisions = new Map<string,string>();
    for (const node of targets) {
      const file = node.file ?? "";
      if (before[file] !== undefined && !revisions.has(file)) revisions.set(file,sourceRevision(before[file]));
      if (node.source.revision !== revisions.get(file)) throw new Error("The file changed. Review the selected elements again.");
    }
    for (const n of targets.sort((a,b)=>b.source.start-a.source.start)) {
      const file=n.file ?? "", source=after[file];
      const current=nodeFrom(typescriptOutline(source,file).outline,"",n.source.start,n.kind) as TypeScriptNode|null;
      if(!current || current.source.start!==n.source.start || current.label!==n.label) throw new Error("The selection changed. Select the elements again.");
      if(["test","profile","flow","headerProfile"].includes(n.kind)) {
        for(const p of (n.kind==="flow" ? planFlowDeletion(after,{...current,file}).patches : deleteEntity(after,{...current,file}))) {
          if(p.after===null) delete after[p.file]; else after[p.file]=p.after;
        }
      } else after[file]=removeTypeScriptStep(source, source, current).text;
    }
    const patches = Object.keys(before).filter(f=>before[f]!==after[f]).map(file=>({file,before:before[file],after:after[file]??null}));
    if(!patches.length) throw new Error("No removable plan elements matched.");
    await editEntities(patches);
    queueDeletedRecordings(targets);
  }
  function removeSelected(nodes:OutlineNode[]){
    return queued(async()=>{
      try {
        if (nodes.length && nodes.every(n => n.path[0] === "@file")) {
          await deleteProjectEntries(nodes);
          return;
        }
        const chosen=new Set(nodes.map(nodeKey)), targets:TypeScriptNode[]=[];
        function visit(n:OutlineNode){if(chosen.has(nodeKey(n))) targets.push(n as TypeScriptNode);else n.children.forEach(visit);}
        checked.outline.forEach(visit);
        if(!targets.length || !api || !await api.confirm({ title: `Delete ${targets.length} selected plan elements?`, message: "Their children are deleted with them.", confirm: "Delete", danger: true }))return;
        await removeTargets(targets,await projectSources());
        offerUndo("Removed selected elements","");
      }catch(error){message=String(error);entityError=message;}
    });
  }
  type RemovalRow = {key:string; node:OutlineNode; trail:string; parents:string[]; removable:boolean};
  let removal = $state.raw<{rows:RemovalRow[]; revision:number; project:string|null} | null>(null);
  let removalKeys = $state<string[]>([]);
  const selectedRemovalKeys = $derived(new Set(removalKeys));
  let removingFlags = $state(false);
  let flagError = $state("");
  function previewFlagRemoval() {
    const rows:RemovalRow[] = [];
    function visit(node:OutlineNode, trail:string, parents:string[]) {
      const key = nodeKey(node);
      if (flagMarksByKey[key]?.colors.length) {
        const removable = "source" in node && !node.path.includes("@caller") &&
          (canRemove(node) || ["test","profile","flow","headerProfile"].includes(node.kind));
        rows.push({key,node,trail,parents,removable});
        if (removable) parents = [...parents,key];
      }
      for (const child of node.children) visit(child, trail ? trail+" › "+node.label : node.label, parents);
    }
    for (const node of tree) visit(node, "", []);
    removal = {rows,revision,project:plan};
    removalKeys = rows.filter(row=>row.removable).map(row=>row.key);
    flagError = "";
  }
  function chooseRemoval(row:RemovalRow, checked:boolean) {
    if (!removal) return;
    const keys = new Set(removalKeys);
    for (const other of removal.rows) {
      if (!other.removable) continue;
      if (other.key === row.key || other.parents.includes(row.key)) {
        if (checked) keys.add(other.key); else keys.delete(other.key);
      }
    }
    if (!checked) for (const parent of row.parents) keys.delete(parent);
    removalKeys = [...keys];
  }
  async function removeFlagged() {
    if (!removal || removingFlags || !removalKeys.length) return;
    const preview = removal, chosen = new Set(removalKeys);
    removingFlags = true;
    try {
      await queued(async () => {
        const before = await projectSources();
        if (plan !== preview.project || revision !== preview.revision) throw new Error("The plan changed. Open the removal preview again.");
        const targets = preview.rows.filter(row=>chosen.has(row.key) && !row.parents.some(key=>chosen.has(key)));
        await removeTargets(targets.map(row=>row.node as TypeScriptNode),before);
      });
      removal = null;
      flagError = "";
      offerUndo("Removed selected flagged elements","");
    } catch (error) { flagError = String(error); }
    finally { removingFlags = false; }
  }
  function movableTools(handle: HTMLElement) {
    const dialog = handle.closest("dialog")!;
    let position: {x:number; y:number} | undefined;
    let drag: {id:number; offsetX:number; offsetY:number} | undefined;
    function place(x:number, y:number) {
      position = {
        x: Math.max(0, Math.min(x, window.innerWidth - dialog.offsetWidth)),
        y: Math.max(0, Math.min(y, window.innerHeight - dialog.offsetHeight)),
      };
      dialog.style.margin = "0";
      dialog.style.inset = `${position.y}px auto auto ${position.x}px`;
    }
    function start(e:PointerEvent) {
      if (!e.isPrimary || e.button !== 0 || (e.target instanceof Element && e.target.closest("button"))) return;
      const box = dialog.getBoundingClientRect();
      drag = {id:e.pointerId, offsetX:e.clientX-box.left, offsetY:e.clientY-box.top};
      handle.setPointerCapture(e.pointerId);
      e.preventDefault();
    }
    function move(e:PointerEvent) {
      if (drag?.id === e.pointerId) place(e.clientX-drag.offsetX,e.clientY-drag.offsetY);
    }
    function finish(e:PointerEvent) {
      if (drag?.id === e.pointerId) drag = undefined;
    }
    function fit() { if (position) place(position.x, position.y); }
    const resize = new ResizeObserver(fit);
    resize.observe(dialog);
    window.addEventListener("resize",fit);
    handle.addEventListener("pointerdown",start);
    handle.addEventListener("pointermove",move);
    handle.addEventListener("lostpointercapture",finish);
    return {destroy() {
      resize.disconnect();
      window.removeEventListener("resize",fit);
      handle.removeEventListener("pointerdown",start);
      handle.removeEventListener("pointermove",move);
      handle.removeEventListener("lostpointercapture",finish);
    }};
  }
  function openDialog(el: HTMLDialogElement) { el.showModal(); }
  function openFlags() {
    if (!flagSets.length) flagSets = [newFlag([])];
    flagError=""; searchOpen = false; flagsOpen = true;
  }
  /** Selects the next or previous flagged element in explorer order. */
  function stepToFlag(keys: string[], delta: 1 | -1) {
    const key = stepFlag(explorerOrder(tree), keys, selected ? nodeKey(selected) : null, delta);
    const node = key ? findNode(tree, key) : null;
    if (node) void select(node, "scroll");
  }

  let extractorReview = $state.raw<{ file: string; source: OutlineNode; name: string; initial: string; index?: number } | null>(null);
  function reviewExtractor(node: OutlineNode, name: string, initial: string, index?: number) {
    // Adding the rule changes the end of its sampler. Anchor the review in the updated text.
    const start = (node as TypeScriptNode).source.start;
    const source = nodeFrom(typescriptOutline(text, activeFile).outline, "", start, node.kind) as TypeScriptNode | null;
    if (source?.source.start !== start) { message = "The sampler moved. Select the extractor again."; return; }
    extractorReview = { file: activeFile, source, name, initial, index };
  }
  async function finishExtractorReview(range?: TextRange) {
    extractorReview = null;
    if (!range) return;
    section = "design";
    view = "code";
    await tick();
    codeEditor?.selectRange(range.from, range.to);
  }
  let searchOpen=$state(false);
  function findInCode(){if(path){flagsOpen=false;searchOpen=true;}}
  const searchDisk=new Map<string,{stamp:string,text:string}>();
  async function searchSources(includeData:boolean): Promise<Record<string,string>> {
    const project=editorProject!;
    const names=[...new Set(["",...project.files.filter(f=>(includeData?/\.(ts|csv|json)$/i:/\.ts$/i).test(f)&&!/(^|\/)(recorded|node_modules|\.git)\//.test(f))])];
    const entries=await Promise.all(names.map(async file=>{
      const abs=absOf(file), buffer=others[abs];
      if(file===activeFile)return [file,text];
      if(buffer && buffer.text!==buffer.saved)return [file,buffer.text];
      const meta=savedFiles.get(file);
      const stamp=meta?.modified==null ? "" : meta.size+":"+meta.modified;
      const cached=searchDisk.get(abs);
      if(stamp && stamp===cached?.stamp)return [file,cached.text];
      const content=await api!.readFile(abs);
      if(stamp)searchDisk.set(abs,{stamp,text:content});
      return [file,content];
    }));
    return Object.fromEntries(entries);
  }
  async function jumpMatch(m:Match){
    await switchFile(m.file);
    if(activeFile!==m.file)return;
    view="code";await tick();codeEditor?.selectRange(m.from,m.to);
  }
  async function replaceFile(file:string,before:string,after:string){
    await switchFile(file);await tick();
    if(file!==activeFile || text!==before)throw new Error("The file changed. Search again.");
    if((!file||file.endsWith(".ts")) && typescriptOutline(after,file).diagnostics.length)throw new Error("Replacement produces invalid TypeScript.");
    await showEdit(after,null);
  }

  function ignoreProblem(problem: Diagnostic, ignore: boolean, accept = false) {
    if (!plan) return;
    const key = problemKey(problem);
    dismissed = dismissed.filter(k => k !== key);
    if (ignore && !accept && problem.code === "slow-extractor") {
      dismissed.push(key);
      return;
    }
    const keys = new Set(ignoredKeys);
    if (ignore) keys.add(key);
    else keys.delete(key);
    ignoredKeys = [...keys];
    storeIgnoredProblems(plan, ignoredKeys);
  }

  async function goToProblem(problem: Diagnostic) {
    const file = fileOf(problem.file || plan || "");
    if (file === null) {
      message = `Problem is outside the open project: ${problem.file}`;
      problemsOpen = false;
      return;
    }
    try { await switchFile(file); } catch (error) { message = String(error); problemsOpen = false; return; }
    if (file !== activeFile) return;
    lastProblem = problemKey(problem);
    problemsOpen = false;
    pendingLine = null;
    section = "design";
    view = "code";
    await tick();
    codeEditor?.goToLine(problem.line || 1, true, problem.column);
  }

  function nextProblem() {
    if (!visibleProblems.length) return;
    const index = visibleProblems.findIndex(problem => problemKey(problem) === lastProblem);
    const next = index < 0
      ? visibleProblems.find(problem => problem.file === path) ?? visibleProblems[0]
      : visibleProblems[(index + 1) % visibleProblems.length];
    return goToProblem(next);
  }

  const commands = $derived<Command[]>([
    { id: "ask-ai", title: "Open agent chat", run: () => showChat() },
    ...(plan ? [{ id: "problems", title: "Problems…", run: () => (problemsOpen = true) }] : []),
    ...(path ? [{ id: "find-replace", title: "Find in project", hint: "Search and replace across files", keys: `${mod}⇧F`, run: findInCode }] : []),
    ...(path && section === "design" ? [{ id: "find-file", title: "Find / Replace", hint: "in the current file", keys: textView ? `${mod}F` : undefined, run: () => editorAction("find") }] : []),
    ...(path && isTypeScript(path) && textView ? [{ id: "definition", title: "Go to Definition", keys: "F12", run: () => codeEditor?.goToDefinition() }] : []),
    { id: "flag-plan", title: "Flag elements", hint: "highlight what matches a pattern in the plan explorer", keys: section === "design" && textView ? undefined : `${mod}F`, run: openFlags },
    { id: "validate", title: "Validate", hint: "run the selected flows once and show each request", keys: `${mod}↵`, run: () => start(true) },
    ...(path ? [{ id: "validation-window", title: "Show validation window", hint: "the requests of the last validation, without starting one", run: () => openValidation() }] : []),
    { id: "run", title: "Run", hint: "start the load of a test", keys: `${mod}R`, run: runPressed },
    { id: "stop", title: "Stop", keys: `${mod}.`, run: stop },
    { id: "save", title: "Save", hint: "the file in the editor", keys: `${mod}S`, run: saveCurrent },
    { id: "studio-settings", title: "Studio settings…", run: openSettings },
    { id: "open", title: "Open plan…", keys: `${mod}O`, run: open },
    { id: "open-folder", title: "Open project…", hint: "a folder with breaktest.config.ts, or a packed project (.btz)", run: openFolder },
    ...(plan ? [{ id: "enable-editor-support", title: "Enable editor support", hint: "TypeScript declarations for Cursor and other editors", run: enableEditorSupport }] : []),
    { id: "new-project", title: "New project…", hint: "a folder with breaktest.config.ts", run: newPlan },
    { id: "new-single-file", title: "New single-file plan (.ts)…", run: newSingleFilePlan },
    { id: "import-har", title: "Import…", hint: "HAR, JMX, NeoLoad, Gatling, k6, Playwright, OpenAPI, curl, or proxy recording", keys: `${mod}I`, run: () => (importing = "import") },
    { id: "import-jmx", title: "Import JMX…", hint: plan ? "add it to the open project" : "convert it to a plan beside the JMX", keys: `${mod}⇧I`, run: () => importJmx() },
    { id: "import-neoload", title: "Import NeoLoad project…", hint: plan ? "add it to the open project" : "convert it to a plan beside the project", run: () => importJmx("neoload") },
    { id: "import-gatling", title: "Import Gatling project…", hint: plan ? "add it to the open project" : "convert a project folder beside the original", run: () => importJmx("gatling") },
    { id: "correlation-rules", title: "Correlation rules…", hint: "built-in, your own and the project's", run: () => (rulesOpen = true) },
    ...(path ? [{ id: "recordings", title: "Recordings…", hint: "what was recorded per request, and what is left over", run: () => (recordingsOpen = true) }, { id: "clean-recordings", title: "Remove orphaned recordings", hint: "recordings no request uses", run: cleanRecordings }] : []),
    ...(path ? [{ id: "save-all", title: "Save all", keys: `${mod}⌥S`, run: async () => { await save(); } }, { id: "save-as", title: "Save as…", hint: "the project in another folder, with or without its results; Studio continues there", keys: `${mod}⇧S`, run: saveAs }, { id: "close-project", title: "Close project", run: closeProject }, { id: "export-pack", title: "Export pack…", hint: "the project as one .btz archive, with or without its data files and its results", run: () => (exportOpen = true) }, { id: "export-single-file", title: "Export single file…", hint: "chosen flows as one .ts plan, with a profile and their tests", run: () => (singleFileOpen = true) }] : []),
    ...(jmx ? [{ id: "jmx-report", title: "Show import report", hint: jmx.summary, run: () => (jmxOpen = true) }] : []),
    ...scriptMarkers.flatMap((m) => agents.map((agent) => ({ id: `translate-${m.line}-${agent}`, title: `Translate ${m.element} "${m.name}" with ${agentName(agent)}`, hint: `imported script · line ${m.line} · ${m.script}`, run: () => void translateHere(m, agent) }))),
    { id: "toggle", title: view === "code" ? "Switch to UI" : "Switch to Code", keys: `${mod}E`, run: () => (view = view === "code" ? "ui" : "code") },
    { id: "help", title: "Keyboard shortcuts", keys: "?", run: () => (help = true) },
    { id: "license", title: "Apache License 2.0", hint: "Free and open source", run: () => showInfo("license", paletteButton) },
    { id: "support", title: "Performance testing help", hint: "Contact Breaking IT for scripting and load testing at scale", run: () => showInfo("support", paletteButton) },
    ...themes.map(({value, label}) => ({id:"theme-" + value, title:"Appearance: " + (value === "system" ? "Follow the system" : label), run:() => theme = value})),
    ...checked.tests.map(([id]) => ({ id: `test-${id}`, title: `Run test: ${id}`, run: () => { changeTest(id); openRun(); } })),
    ...flatten(checked.outline).map(({ node, trail }) => ({ id: `go-${nodeKey(node)}`, title: node.label, hint: `${node.kind}${trail ? ` · ${trail}` : ""}${node.file ? ` · ${node.file}` : ""} · line ${node.line}`, run: () => void select(node) })),
  ]);

  function flagsShortcut(event: KeyboardEvent) {
    // The floating validation panel's frame has the keys when it opens: its search takes Find.
    const panel = event.target instanceof Element ? event.target.closest(".validation-panel")?.querySelector(".validation[data-local-find]") ?? null : null;
    if (!isFindShortcut(event) || openLocalFind(event, panel) || !path) return;
    if (event.target instanceof Element && event.target.closest("dialog")) return;
    event.preventDefault();
    event.stopPropagation();
    if (section === "design" && textView) void editorAction("find");
    else openFlags();
  }

  function keydown(event: KeyboardEvent) {
    // A key can come from something that is no element (the window, the document).
    const origin = event.target instanceof Element ? event.target : null;
    if (origin?.closest(".agent-chat, dialog")) return;
    if (askShortcut(event) && section === "design" && !textView && inspectedNode && "source" in inspectedNode &&
        (origin === document.body || origin?.closest(".typescript-inspector"))) {
      event.preventDefault();
      const bounds = origin === document.body ? null : origin?.getBoundingClientRect();
      if (!event.repeat) elementAgent?.open(inspectedNode, bounds?.left ?? innerWidth / 3,
        bounds?.bottom ?? innerHeight / 3, inspectorField(origin));
      return;
    }
    const command = event.metaKey || event.ctrlKey;
    const typing = !!origin?.closest("input, select, textarea, .cm-editor, .dropdown");
    if (command && !textView && !event.defaultPrevented && (origin?.closest(".typescript-inspector") || origin === document.body) && (event.key.toLowerCase()==="z" || (event.ctrlKey && event.key.toLowerCase()==="y"))) {
      const field = origin instanceof HTMLInputElement || origin instanceof HTMLTextAreaElement ? origin : null;
      if (field && field.value !== field.defaultValue && document.activeElement===field) return;
      event.preventDefault();
      void undoFromExplorer(event.shiftKey || event.key.toLowerCase()==="y",false);
      return;
    }
    if (command) {
      // The same ids as the application menu, which shows these shortcuts.
      if (event.shiftKey && event.key.toLowerCase() === "f") { event.preventDefault(); runMenu("find-replace", "keyboard"); return; }
      if (event.shiftKey && event.key.toLowerCase() === "i") { event.preventDefault(); runMenu("import-jmx"); return; }
      if (event.altKey && event.code === "KeyS") { event.preventDefault(); runMenu("save-all"); return; }
      if (event.shiftKey && event.key.toLowerCase() === "s") { event.preventDefault(); runMenu("save-as"); return; }
      const actions: Record<string, string> = { s: "save", o: "open-plan", i: "import-har", k: "palette", p: "palette", e: "toggle-mode", r: "run", ".": "stop", Enter: "validate" };
      if (event.key.toLowerCase() === "d" && !event.shiftKey && !event.altKey && !typing && section === "design" && selected?.kind === "request") {
        event.preventDefault();
        if (!event.repeat) void duplicateItem(selected);
        return;
      }
      if (event.key.toLowerCase() === "t" && !event.shiftKey && !event.altKey) { if (typing) return; event.preventDefault(); if (selected?.path[0] === "@ts") void toggleStep(selected); return; }
      const action = actions[event.key];
      if (action) {
        event.preventDefault();
        runMenu(action);
      }
    } else if (event.key === "?" && !typing) {
      help = true;
    } else if (event.key === "Escape") {
      // The floating validation panel hides when nothing else takes the key.
      const other = help || typing || palette || importing || rulesOpen || recordingsOpen || jmxOpen || exportOpen || singleFileOpen || saveAsOpen || packToOpen !== null || jmxImport !== null || notes.length > 0;
      help = false;
      if (!other && validationOpen && !validationDetached) closeValidation();
    }
  }

  /** Follows a load run again that Studio's engine was on when this interface started. */
  function restoreRun(run: AttachedRun) {
    runMode = "run"; running = true;
    baselineKey = historyKey(run.path, run.test);
    const started = run.entries[0]?.at ?? Date.now();
    runStartMs = started;
    appendRunLog(`[info] Starting load test ${run.test}`, new Date(started));
    for (const { at, event, line } of run.entries) {
      if (event) runEvent(event, at);
      else if (line !== undefined) appendRunLog(line, new Date(at));
    }
    ({ ticks, clock: metricClock } = restoreCharts(run));
    runErrors = run.errors;
  }
  /** Makes a run that another process started this window's run, and shows it live. Returns why it
   * could not. */
  async function followRun(id: string): Promise<string> {
    if (!api || !plan) return "no project is open";
    if (running || starting || generators.busy) return "another test is running in this window";
    starting = true;
    runFeed.hold();
    let run: AttachedRun | null = null;
    try {
      await api.followRun(plan, id);
      run = await api.attachRun();
      if (!run) return "the test has just ended";
      agentRun = false; runPausedAt = undefined; stopping = false; forceStopping = false; engineInfo = "";
      clearRun(); closeValidation();
      restoreRun(run);
      showRun(run);
      return "";
    } catch (error) {
      return String(error).replace(/^Error: /, "");
    } finally {
      starting = false;
      runFeed.release(run?.seq);
    }
  }
  function showRun(run: Pick<AttachedRun, "test" | "name" | "description">) {
    changeTest(run.test);
    runTitle = run.name;
    if (activeRun) lastRun = run.name; // a distributed run is reviewed in Results
    description = run.description;
    section = "run"; reviewLast = false;
  }
  /** Shows the project and the live dashboard of the run this interface found under way. */
  async function showRestored(run: Pick<AttachedRun, "path" | "test" | "name" | "description">) {
    await openPath(run.path);
    if (!plan) return;
    showRun(run);
  }
  const runFeed = new RunFeed();
  let stopRunListeners: Promise<(() => void)[]> | undefined;
  onDestroy(() => void stopRunListeners?.then((stops) => stops.forEach((stop) => stop())));
  /** What a load run's engine reports, now or at `at` when it is restored. */
  const runEvent = (event: EngineEvent, at?: number) => {
    const time = at === undefined ? performance.now() : monotonic(at);
    if (!runMode) return; // of a run this interface did not start and cannot follow
    for (const line of eventLogLines(event)) appendRunLog(line, at === undefined ? undefined : new Date(at));
    if (event.type === "engine") {
      engineInfo = `${event.path} · PID ${event.pid}`;
      localStartup="scripts";
    }
    else if (runMode === "validate") queueValidation(event);
    else if (event.type === "stopping") { stopping = true; forceStopping ||= !!event.force; }
    else if (event.type === "paused") runPausedAt ??= time;
    else if (event.type === "resumed" && runPausedAt !== undefined) {
      if (workload) workload = { ...workload, start: workload.start + time - Math.max(workload.start, runPausedAt) };
      runPausedAt = undefined;
    }
    else if(event.type==="workloadStarted") { workload={start:performance.now() - (Date.now()-event.startMs),duration:event.durationSeconds}; }
    else if(event.type==="savedRun") savedRun=event;
    else if(event.type==="runCreated") liveRunId=event.id;
    else if(event.type==="runClock") { localStartup="metrics"; runStartMs=event.startMs; runPrecision=event.metricsPrecision; }
    else if(event.type==="errorHistory") errorHistory=event;
    else if(event.type==="scatterHistory") {
      if(scatterKey && JSON.stringify(event.series)===scatterKey) {
        rawPoints=new Map([[scatterKey,rawSamples(liveScatter.snapshot(event.points))]]);
      }
    }
    else if(event.type==="rawPoints") {
      if (!metricClock) {
        let earliest = Infinity;
        for (const row of event.rows) for (const point of row.points ?? []) earliest = Math.min(earliest, point[0]);
        if (Number.isFinite(earliest)) observeMetric((earliest-runStartMs)/1000);
      }
      collectPoints(event.rows);
    }
    else if (event.type === "tick") addTick(event);
    else if (event.type === "summary") { summary = event; if (at === undefined) rememberRun(event); }
  };
  onMount(async () => {
    api = await backend;
    ready = true;
    scheduleUpdateChecks();
    void reportLastUpdate();
    if (!isPreview) void refreshRecentNames(api);
    // The translator starts as the chat's agent (Assistant.svelte keeps it), else the first found.
    api.agents().then((found) => { chatAgents = found; translator = found.includes(defaultAgent) ? defaultAgent : (found[0] ?? ""); }).catch(() => {});
    const runExit = (code: number | null) => {
      if (!runMode) return;
      const thresholdsFailed = runMode !== "validate" && failedOnlyThresholds(summary, code, !!savedRun);
      const stoppedCleanly = stopping && code === 0;
      appendRunLog(forceStopping ? "[info] Test force stopped" : stoppedCleanly ? "[info] Test stopped" : code === 0 ? "[info] Engine finished"
        : thresholdsFailed ? `[info] Engine finished; ${failedRules(summary!)} threshold(s) failed`
        : `[error] Engine ended (exit ${code ?? "unknown"})`);
      running = false;
      if (runMode === "validate") { flushValidation(); dispatch({ type: "exit", code }); }
      else {
        exitCode = forceStopping ? undefined : code; historyRevision++; reviewLast = true;
        // A run whose engine failed, or that was not saved, stays on the Run tab with its log;
        // "New run" returns to the form.
        if (savedRun && (stopping || code === 0 || thresholdsFailed)) showEndedRun(savedRun.id);
      }
    };
    stopRunListeners = Promise.all([
      api.onEvent((event, seq) => runFeed.receive(() => runEvent(event), seq)),
      api.onLog((line, seq) => runFeed.receive(() => appendRunLog(line), seq)),
      api.onExit((code) => runFeed.receive(() => runExit(code))),
    ]);
    await stopRunListeners;
    const ownRun = await api.attachRun().catch((error) => { message = `Cannot follow the running test: ${error}`; return null; });
    if (ownRun) restoreRun(ownRun);
    runFeed.release(ownRun?.seq);
    const underWay = ownRun ?? (isDesktop ? await generators.restored : null);
    // The detached validation window: what it asks for, and that it was closed. One that is
    // still there from before this window loaded gets the state as it is now.
    void mainLink(wireCommand, () => reattach(NO_PICK)).then((link) => {
      validationLink = link;
      if (validationDetached) { host.open(); replicaLive = true; snapshots.request("", -1); }
    });
    const initial = underWay ? null : await api.initialPath();
    if (underWay) await showRestored(underWay);
    else if (initial && /\.har$/i.test(initial)) {
      importFrom = initial;
      importing = "import";
    } else if (initial) {
      try {
        const resume = isDesktop ? await invoke<{file:string; text:string; dirtyFiles:Record<string,string>} | null>("initial_editor") : null;
        await openPath(initial);
        if (resume && plan) {
          for (const [file, buffer] of Object.entries({...resume.dirtyFiles,[resume.file]:resume.text})) {
            const relative = fileOf(file);
            if (relative === null || (relative && !savedFiles.has(relative))) throw new Error("Could not restore editor file " + file);
            await switchFile(relative);
            changed(buffer);
          }
          await switchFile(fileOf(resume.file)!);
          clearTimeout(checkTimer); await recheck();
        }
      } catch(error) { message=String(error); }
    }
  });
</script>

<svelte:window onkeydowncapture={flagsShortcut} onkeydown={keydown} onfocus={() => void refreshFiles()} />


<div class="app" class:has-plan={path !== null}>
  <header class="bar">
    <div class="project-identity"><strong class="product">BreakTest Studio</strong>
    {#if path}
      <span class="plan" title={(root ? root + " · " : "") + fileName + (dirty ? " · Unsaved changes" : "")}>{checked.name ?? fileName}{dirty ? " •" : ""}</span>
    {/if}
    </div>
    {#if path}
      <nav class="modes sections" aria-label="Project views">
        <button class:on={section==="design"} aria-current={section==="design" ? "page" : undefined} onclick={()=>section="design"}>Design</button>
        <button class:on={section==="run"} aria-current={section==="run" ? "page" : undefined} onclick={openRun} class:active-run={activeRun || generators.busy} aria-label={activeRun ? "Run (active)" : "Run"}>Run</button>
        <button class:on={section==="results"} aria-current={section==="results" ? "page" : undefined} onclick={openResultsList}>Results</button>
      </nav>
    {/if}
    <div class="bar-actions">
    {#if path && section==="design"}
      <button onclick={() => runMenu("import-har")} title={`Import (${mod}I)`}>Import</button>
    {/if}
    {#if path}<button class:on={assistantOpen} aria-pressed={assistantOpen} onclick={() => showChat(true)} title={chatDetached ? "Show detached chat" : section === "design" ? "Chat with an agent about the project" : section === "run" ? "Chat with an agent about this run" : "Chat with an agent about these results"}>Chat</button>{/if}
    {#if path && section==="design"}
      <div class="modes" role="tablist">
        <button class:on={view === "ui"} onclick={() => (view = "ui")} role="tab" aria-selected={view === "ui"}>UI</button>
        <button class:on={view === "code"} onclick={() => (view = "code")} role="tab" aria-selected={view === "code"}>Code</button>
      </div>
      <div class="validation-actions">
        <button onclick={() => openValidation()} title="Open the validation window">Validate</button>
      </div>
    {/if}
    {#if path && generators.busy}
      <button disabled={generators.stopping} title="Pause or resume the load schedule. Active users continue working." onclick={()=>generators.send({type:generators.paused?"resume":"pause"})}>{generators.paused?"Resume":"Pause"}</button>
      <button disabled={generators.stopping} onclick={stop}>{generators.finalizing?"Saving…":generators.stopping?"Stopping…":"Stop"} <kbd>{mod}.</kbd></button>
    {:else if path && running}
      {#if finalising}
        <span class="finalising" role="status">Finalising results…</span>
      {:else if activeRun}
        <button disabled={stopping} onclick={() => api?.pause(runPausedAt === undefined).catch(error => { message = String(error); })} title="Pause or resume the load schedule. Active users continue working.">{runPausedAt === undefined ? "Pause" : "Resume"}</button>
      {/if}
      <button onclick={stop} disabled={forceStopping || (stopping && runMode==="validate")}>{stopping ? (activeRun ? "Force stop" : "Stopping…") : "Stop"} <kbd>{mod}.</kbd></button>
    {/if}
    <button bind:this={paletteButton} class="ghost" onclick={() => (palette = true)} title="Command palette"><kbd>{mod}K</kbd></button>
    </div>
  </header>

  {#if path === null}
    <main class="welcome">
      <Backdrop />
      <h1>BreakTest Studio</h1>
      <p class="dim">Open a TypeScript project to edit, validate and run it.</p>
      <div class="start">
        <button class="primary" onclick={newPlan}>Create new project</button>
        <button onclick={openFolder}>Open project</button>
      </div>
      {#if footerLabel(update)}<button class="ghost update" onclick={() => changeUpdate({ type: "open" })} title={updateHeadline(update.check!)}>{footerLabel(update)}</button>{/if}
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
      <footer class="resources">
        <a href={helpLinks.breaktest} target="_blank" rel="noopener noreferrer" onclick={e => openHelpLink(e, "breaktest")}>breaktest.io ↗</a>
        <button onclick={e => showInfo("license", e.currentTarget)}>Apache License 2.0</button>
        <button onclick={e => showInfo("support", e.currentTarget)}>Get performance testing help from Breaking IT</button>
      </footer>
      {#if linkError && !info}<p class="bad" role="alert">{linkError}</p>{/if}
      {#if message}<p class="bad" role="alert">{message}</p>{/if}
    </main>
  {:else}
    {#key plan}<ElementAgent bind:this={elementAgent} reference={referenceElement} ask={askAgent} />{/key}
    <ChatDock bind:this={chatDock} open={assistantOpen} left={outlineRight}>
    <div class="workspace-shell" hidden={section!=="design"}><Workspace bind:outlineRight {maximized}
      onReset={()=>{maximized=false;chatDock?.reset();}} {flagCount} onFlags={openFlags}>
      {#snippet toolbar(reset)}
        <EditorToolbar file={editorFile || nameOf(plan!)} fullPath={absOf(editorFile)} modified={!previewShown && text !== savedText}
          preview={previewShown} {maximized} {idsShown}
          back={!navigating && navigation.index > 0 ? () => navigateEditor(-1) : undefined}
          forward={!navigating && navigation.index + 1 < navigation.places.length ? () => navigateEditor(1) : undefined}
          onOpen={() => quickOpen = true} onFind={() => editorAction("find")} onProjectFind={findInCode}
          onFormat={() => editorAction("format")} onCopy={copyEditorPath} onMaximize={() => maximized = !maximized}
          onReset={reset} onIds={toggleIds} />
      {/snippet}
      {#snippet outline()}
        {#key plan}<Outline onAsk={(node,x,y)=>elementAgent?.open(node,x,y)} manifestFile={nameOf(plan!)} onValidate={!running ? flow=>{validationChoice=flow;targetPick={target:flow,context:flowContext()};void start(true);} : undefined} onFolder={isDesktop ? folder=>{newFolderParent=folder;newFolderName="";folderError="";} : undefined} onNewFile={folder=>{fileDialog={mode:"new",folder,name:"",error:"",busy:false};}} onRename={node=>{fileDialog={mode:"rename",node,name:node.label,error:"",busy:false};}} onOpenResult={openExplorerResult} onEntity={beginEntity} {emptyFolders} onNewFolder={newFolder} onRenameFolder={beginRenameFolder} onRemoveFolder={removeFolder} onMoveToFolder={moveItems} bind:this={outlineView} onUndo={undoFromExplorer} nodes={tree} onRemove={removeItem} onRemoveMany={removeSelected} onToggle={toggleStep} onDuplicate={duplicateItem} onExtract={extractItem} {scriptActions} onDefaultProfile={makeDefaultProfile} selected={outlineSelected ?? (selected ? nodeKey(selected) : "")} onSelect={(node) => select(node, "scroll")} onMove={move} onAdd={add} onAddFunction={addFunction} onCsv={addProfileCsv} remembered={lastShown} flags={flagMarksByKey} onToggleFlag={(node)=>{const key=nodeKey(node);flags=flags.includes(key)?flags.filter(f=>f!==key):[...flags,key];}} current={outlineCurrent()} />{/key}
        {#if checked.outline.length === 0}<p class="dim pad">The outline appears when the plan can be read.</p>{/if}
      {/snippet}
      {#snippet editor()}
        {#if previewShown && filePreview}
          <div class="pane file-preview">
            <p class="preview-bar" role="status">
              <span>Read-only preview: the first {lineCount(filePreview.text).toLocaleString("en-US")} lines ({sizeLabel(filePreview.text.length)}) of {sizeLabel(filePreview.size)}. Too large to open in the editor; edit it in another program.</span>
            </p>
            {#key filePreview}<Editor bind:this={previewEditor} {idsShown} text={filePreview.text} file={filePreview.file} readonly diagnostics={[]} onChange={() => {}} />{/key}
          </div>
        {/if}
        <div class="pane" class:hidden={!textView || previewShown}>
          <Editor {idsShown} bind:this={codeEditor} onAsk={askAgent} {text} file={path ?? ""} diagnostics={activeDiagnostics} onPointerEdit={cancelExplorerReveal} onChange={(next) => { cancelExplorerReveal(); changed(next); }} project={editorProject} />
        </div>
        {#if !textView}<div class="pane" role="group" aria-label="Plan element inspector" oncontextmenu={event=>elementAgent?.inspector(event, inspectedNode)}><TypeScriptInspector browserUse={checked.browser} onReviewExtractor={reviewExtractor} onRenameTest={(from,to)=>renameSelectedEntity("test",from,to)} onRenameProfile={(from,to)=>renameSelectedEntity("profile",from,to)} node={inspectedNode} {text} onEdit={editInspectorSource} readFile={(file)=>editorProject!.read(file)} api={api!} planPath={plan!} outline={checked.outline} validationSamples={validation.samples} validationStale={validation.stale} config={configText} folder={base} files={projectFileList} onOpenFile={(file) => void openProjectFile(file)} onFilesChanged={() => void refreshFiles()} /></div>{/if}
      {/snippet}
    </Workspace></div>
    {#if section==="run"}
      <main class="run-screen" class:dashboard={activeRun || reviewLast || generators.busy} aria-label="Run">
        {#if generators.busy}
          {#if !generators.ticks.length}
            <RunStartup session={generators} step={generators.startup} name={runTitle.trim()||selectedRunTest} {stop} stopping={generators.stopping}/>
          {:else}
            {#if generators.notice || generators.error || (!generators.finalizing && (generators.stopping || delivery.highest >= 0.5))}
            <div class="distributed-summary">
              <DeliveryStatus status={delivery} total={Object.keys(generators.live).length} stopping={generators.stopping} finalizing={generators.finalizing} />
              {#if generators.notice}<span role="status">{generators.notice}</span>{/if}
              {#if generators.error}<span role="alert">{generators.error}</span>{/if}
            </div>
            {/if}
            <Results {plan} generators={generators.live} liveRunId={generators.runId ?? null} runName={runTitle.trim()||selectedRunTest} onNavigate={navigateSample}
              mode="run" pending={NONE} phase={generators.finalizing?"Saving results and calculating the summary…":generators.paused?"Schedule paused · Active users continue working":generators.stage} running samples={NONE}
              runStartMs={generators.startMs} liveClockStart={generators.clockStart}
              runPausedAt={generators.pausedAt} stopping={generators.stopping} finalizing={generators.finalizing}
              onScatter={generators.selectScatter} rawPoints={generators.rawPoints}
              scatterMessage={generators.scatterMessage || undefined}
              ticks={generators.ticks} runErrors={generators.recentErrors}
              summary={null} logs={generators.logs} exitCode={undefined}/>
          {/if}
        {:else if activeRun || reviewLast}
          {#if activeRun && !metricClock && !summary}
            <RunStartup step={localStartup} name={lastRun} {stop} {stopping}/>
          {/if}
          <Results {api} {plan} onAnalyze={analyzeRun} runName={lastRun} onCompare={!activeRun && savedRun ? ()=>{
            window.history.pushState({...window.history.state,studioResult:{plan,baseline:savedRun!.id}}, "");
            section="results";
          } : undefined} bind:this={runDashboard} onZoom={range=>runRange=range} onNewRun={activeRun ? undefined : openRun} onNavigate={navigateSample} onRequestEdit={editRequest} onScatter={selectScatter} {savedRun} {liveRunId} mode="run" pending={NONE} phase="" running={activeRun} samples={NONE} runStartMs={metricStartMs} liveClockStart={metricClock?.zeroAt} {workload} {runPausedAt} {stopping} {runPrecision} {rawPoints} scatterMessage={savedScatterState.message || undefined} scatterLoading={savedScatterState.loading} {runErrors} {errorHistory} {ticks} {summary} {logs} {exitCode} />
        {:else}
          <form class="run-setup" onsubmit={e=>{e.preventDefault(); void start(false,selectedRunTest);}}>
            <h1>Start a run</h1>
            <div class="test-choice"><label for="run-test-choice">Test</label>
              <Dropdown disabled={generators.busy} id="run-test-choice" placeholder="Select a test" aria-label="Test" value={selectedRunTest} onchange={changeTest} options={testOptions(checked.outline, checked.tests.map(([id])=>id))} />
              <button type="button" disabled={!runTestNode} onclick={viewRunTest}>View</button>
              {#if selectedRunTest}<small class="dim">{plannedLoad || "Load determined by test configuration"}</small>{/if}
            </div>
            <label>Run name<input disabled={generators.busy} placeholder={selectedRunTest} bind:value={runTitle} /></label>
            <label>Description<textarea disabled={generators.busy} rows="3" bind:value={description}></textarea></label>
            {#if isDesktop}
              {#if plan}{#key plan}<MonitoringSetup bind:saving={savingMonitoring} path={plan} test={selectedRunTest} session={generators} />{/key}{/if}
              <LoadGenerators session={generators} refresh={refreshAssignments} showResults={()=>showResult(generators.result?.id)}/>
            {/if}
            {#if !checked.tests.length}<p class="dim">Create a test in Design to start a run.</p>{/if}
            {#if lastRun}<p>{lastRun} · {exitCode === 0 ? (stopping ? "Stopped" : "Finished") : exitCode === undefined ? "Stopped" : failedOnlyThresholds(summary, exitCode, !!savedRun) ? (stopping ? "Stopped" : "Thresholds failed") : "Failed"} <button type="button" onclick={()=>reviewLast=true}>View last run</button></p>{/if}
            <button type="submit" class="primary start-test" disabled={running || savingMonitoring || !selectedRunTest || generators.busy || generators.cloud.stopping || (generators.enabled && !generators.ready)}>
              <span class="play-icon" aria-hidden="true"></span>Start test
            </button>
            <button type="button" class="command-link" aria-haspopup="dialog" disabled={!selectedRunTest} onclick={showSelectedCommand}>Command line</button>
          </form>
        {/if}
      </main>
    {:else if section==="results" && api && plan}
      {#key plan}<RunHistory onAnalyze={analyzeRun} config={configText} bind:this={runHistory} {api} {plan} tests={checked.tests.map(([id])=>id)} folders={testFolders(checked.outline)} revision={historyRevision} liveRunId={followedRunId} onOpenLive={openRun} onFollow={run=>followRun(run.id)} onView={shown=>resultsBrief=shown}/>{/key}
    {/if}
    {#snippet chat()}
      {#key plan}
        <ChatHost bind:this={assistant} bind:detached={chatDetached} {openEvidence}
          context={{path:plan!, defaultAgent, section, theme, focus:chatFocus(chatViewNow(), activeFile || (plan ? nameOf(plan) : ""), selected?.kind === "file" ? undefined : selected?.label)}}
          open={assistantOpen} sync={syncAgent} onClose={()=>chatOpen[section]=false} onAttach={()=>chatOpen[section]=true} undoTurn={undoChatTurn} />
      {/key}
    {/snippet}
    </ChatDock>
    <footer class="status">
      <button class="ghost" onclick={() => problemsOpen = true} aria-label="Show problems" aria-haspopup="dialog">
        {#if visibleErrors}<span class="bad">✕ {visibleErrors}</span>{/if}
        {#if visibleWarnings}<span class="warn">▲ {visibleWarnings}</span>{/if}
        {#if visibleProblems.length}<span class="first">{visibleProblems[0].message}</span>
        {:else if !ignoredProblems.length}<span class="ok">✓ No problems</span>{/if}
        {#if ignoredProblems.length}<span class="dim">{ignoredProblems.length} ignored</span>{/if}
      </button>
      <span class="spacer"></span>
      {#if message}<span class="dim">{#if undoOffer?.message === message}{undoOffer.head}{" — "}<button class="ghost undo" onclick={() => void undoFromExplorer()}>Undo</button>{message.slice(undoOffer.head.length)}{:else}{message}{/if}</span>{/if}
      {#if isPreview}<span class="warn">Browser preview: stand-in data</span>{/if}
      {#if footerLabel(update)}<button class="ghost update" onclick={() => changeUpdate({ type: "open" })} title={updateHeadline(update.check!)}>{footerLabel(update)}</button>{/if}
      <button class="ghost" onclick={() => (help = true)}>Shortcuts <kbd>?</kbd></button>
    </footer>
  {/if}
</div>

{#if commandPreview}
  <dialog class="preferences command-preview" aria-labelledby="run-command-title" use:openDialog oncancel={()=>commandPreview=""}>
    <h2 id="run-command-title">Run from command line</h2>
    {#if generators.enabled && commandPreview.includes("--lg-studio")}
      <p class="dim">Uses this user’s saved generator credentials and connection settings.</p>
      {#if commandPreview.includes("--lg-listen=")}
        <p>Close Studio before running this command so the CLI can listen on the same port. Incoming generators reconnect automatically.</p>
      {/if}
    {/if}
    <label>{windowsShell ? "PowerShell 7.3+" : "Terminal"} command
      <textarea readonly rows="6" value={commandPreview} bind:this={commandField}></textarea>
    </label>
    <div class="actions"><span role="status">{copyStatus}</span><button onclick={()=>commandPreview=""}>Close</button><button class="primary" onclick={()=>copyRunCommand(commandField)}>Copy command</button></div>
  </dialog>
{/if}

{#if problemsOpen && plan}
  <Problems {confirmed} accepted={ignoredKeys} onConfirm={problem => {
      const key = problemKey(problem);
      confirmed = confirmed.includes(key) ? confirmed.filter(k => k !== key) : [...confirmed, key];
    }} onAccept={problem => ignoreProblem(problem, true, true)} active={visibleProblems} ignored={ignoredProblems} last={lastProblem} fileLabel={file => fileOf(file) || file.split(/[\\/]/).at(-1) || fileName}
    onGo={goToProblem} onIgnore={problem => ignoreProblem(problem, true)} onRestore={problem => ignoreProblem(problem, false)} onClose={() => problemsOpen = false} />
{/if}

{#if newProjectOpen}
  <dialog class="preferences" aria-labelledby="new-project-title" use:openDialog oncancel={event => { if (creatingProject) event.preventDefault(); else newProjectOpen = false; }}>
    <h2 id="new-project-title">New project</h2>
    <form onsubmit={event => { event.preventDefault(); void createProject(); }}>
      <label>Project name <input bind:value={newProjectName} required disabled={creatingProject} /></label>
      <label>Parent folder <input readonly value={newProjectParent} placeholder="Choose where to create the project folder" /></label>
      <button type="button" onclick={chooseProjectParent} disabled={creatingProject}>Choose folder…</button>
      {#if newProjectError}<p class="bad" role="alert">{newProjectError}</p>{/if}
      <div class="actions">
        <button type="button" onclick={() => newProjectOpen = false} disabled={creatingProject}>Cancel</button>
        <button type="submit" class="primary" disabled={creatingProject || !newProjectName.trim() || !newProjectParent}>{creatingProject ? "Creating…" : "Create project"}</button>
      </div>
    </form>
  </dialog>
{/if}
{#if supportShown && support.phase !== "idle" && !settingsOpen}
  <BrowserSupport state={support} onInstall={(choice) => void installSupport(choice)} onCancel={() => void api?.browserInstallCancel?.()} onDismiss={() => { changeSupport({ type: "dismiss" }); supportShown = false; }} onContinue={running ? undefined : () => continueAfterSupport()} onRunAnyway={running ? undefined : () => continueAfterSupport(true)} />
{/if}
{#if update.open && (update.check || update.report)}
  <UpdateDialog state={update} blocked={updateBlocker(running || generators.busy, holdsMachines)} unsaved={unsavedNote(dirty)} onInstall={() => void installUpdate()} onCancel={() => void api?.updateInstallCancel?.()} onClose={() => changeUpdate({ type: "close" })} onPage={openUpdatePage} />
{/if}
{#if settingsOpen}
  <dialog class="preferences studio-settings" aria-labelledby="studio-settings-title" use:openDialog oncancel={()=>settingsOpen=false}>
    <h2 id="studio-settings-title">Studio settings</h2>
    <div class="settings-tabs" role="tablist" aria-label="Settings groups">
      {#each settingsTabs as tab (tab.id)}
        <button type="button" role="tab" id={"settings-tab-"+tab.id} aria-controls="settings-panel" aria-selected={settingsTab===tab.id} tabindex={settingsTab===tab.id ? 0 : -1} onclick={()=>settingsTab=tab.id} onkeydown={settingsTabKey}>{tab.label}</button>
      {/each}
    </div>
    <div class="settings-panel" id="settings-panel" role="tabpanel" aria-labelledby={"settings-tab-"+settingsTab}>
    {#if settingsTab === "general"}
      <label>Default project directory <span class="with-button"><input bind:value={directory} placeholder="System default" />
        <button onclick={async()=>{const folder=await api?.pickFolder(directory || undefined); if(folder)directory=folder;}}>Browse…</button></span></label>
      <label>Default AI CLI <Dropdown aria-label="Default AI CLI" bind:value={agentPreference} options={catalog.map(a=>({value:a.id,label:a.label}))} /></label>
      {#if api?.updateCheck}<fieldset><legend>Updates</legend>
        <label class="crosshair-option"><input type="checkbox" bind:checked={updateAuto} /> Check for updates automatically</label>
        <div class="update-now">
          <button onclick={() => void checkUpdatesNow()} disabled={updateChecking}>{updateChecking ? "Checking…" : "Check for updates now"}</button>
          {#if update.check?.newer}<button class="primary" onclick={() => changeUpdate({ type: "open" })}>{update.check.installable ? "Install…" : "Download…"}</button>{/if}
        </div>
        {#if updateResult}<p role="status">{updateResult}</p>{/if}
      </fieldset>{/if}
    {:else if settingsTab === "display"}
      <label>Appearance <Dropdown aria-label="Appearance" value={appearance} onchange={v=>appearance=v as Theme} options={[...themes]} /></label>
      <label class="crosshair-option"><input type="checkbox" bind:checked={shareChartCursor} /> Shared crosshair across graphs</label>
      <fieldset><legend>Date and time</legend>
        <div class="date-time">
          <label>Date format <Dropdown aria-label="Date format" bind:value={dateTime.date} options={dateFormats} /></label>
          <label>Time format <Dropdown aria-label="Time format" bind:value={dateTime.time} options={timeFormats} /></label>
        </div>
        <label>Time zone <Dropdown searchable aria-label="Time zone" bind:value={dateTime.zone} options={zones} /></label>
        <p class="dim">Now: {formatDateTime(settingsOpenedAt, { zone: true }, $state.snapshot(dateTime))}</p>
      </fieldset>
    {:else if settingsTab === "recording"}
      <label>Default HTTP proxy <input bind:value={proxy} placeholder="http://localhost:8080" /></label>
      <fieldset disabled={!recorderSettingsReady}><legend>Proxy recording certificates</legend>
        <label>Lifetime for new certificates (days) <input type="number" min="1" max="365" step="1" bind:value={caDays} /></label>
        <label>Certificate folder <input readonly value={caFolder} placeholder="~/.bt/recorder-ca" /></label>
        <button onclick={async()=>{const folder=await api?.pickFolder(caFolder || undefined); if(folder)caFolder=folder;}}>Choose folder…</button>
        {#if caFolder}<button onclick={()=>caFolder=""}>Use default folder</button>{/if}
        {#if recorderSettingsError}<p role="alert">Could not read the saved recorder settings ({recorderSettingsError}). Saving replaces them with the values above.</p>{/if}
      </fieldset>
    {:else if settingsTab === "browser"}
      <div class="browser-settings">
        <BrowserSupport inline state={support} onInstall={(choice) => void installSupport(choice)} onCancel={() => void api?.browserInstallCancel?.()} onRefresh={() => void refreshSupport(true)} />
      </div>
    {/if}
    </div>
    {#if settingsError}<p role="alert">{settingsError}</p>{/if}
    <div class="actions"><button onclick={()=>settingsOpen=false}>Cancel</button><button class="primary" onclick={saveSettings} disabled={!recorderSettingsReady}>Save settings</button></div>
  </dialog>
{/if}
{#if fileDialog}
  <dialog class="preferences" use:openDialog oncancel={()=>fileDialog=null}>
    <h2>{fileDialog.mode === "new" ? "New file" : "Rename " + (fileDialog.node.kind === "folder" ? "directory" : "file")}</h2>
    <form onsubmit={e=>{e.preventDefault();void submitFileDialog();}}>
      <p class="dim">{fileDialog.mode === "new" ? "In " + (fileDialog.folder || "the project folder") : fileDialog.node.file}</p>
      <label>Name <input required bind:value={fileDialog.name} use:selectStem oninput={()=>{if(fileDialog)fileDialog.error="";}}/></label>
      {#if fileDialog.mode === "rename"}<p class="dim">Imports of it are not updated: the check shows where they point.</p>{/if}
      {#if fileDialog.error}<p role="alert">{fileDialog.error}</p>{/if}
      <div class="actions"><button type="button" onclick={()=>fileDialog=null}>Cancel</button><button class="primary" disabled={fileDialog.busy}>{fileDialog.mode === "new" ? "Create" : "Rename"}</button></div>
    </form>
  </dialog>
{/if}
{#if newFolderParent!==null}
  <dialog class="preferences" use:openDialog oncancel={()=>newFolderParent=null}>
    <h2>New directory</h2>
    <form onsubmit={e=>{e.preventDefault();void createDirectory();}}>
      <label>Name <input required bind:value={newFolderName}/></label>
      {#if folderError}<p role="alert">{folderError}</p>{/if}
      <div class="actions"><button type="button" onclick={()=>newFolderParent=null}>Cancel</button><button class="primary">Create</button></div>
    </form>
  </dialog>
{/if}
{#if folderDialog}
  {@const dialog = folderDialog}
  <dialog class="preferences" use:openDialog oncancel={()=>folderDialog=null}>
    <h2>{dialog.title}</h2>
    <form onsubmit={e=>{e.preventDefault();void submitFolderDialog();}}>
      {#if dialog.choose}
        <label>Folder <Dropdown aria-label="Folder" bind:value={dialog.choice} options={[{value:"",label:"Not in a folder"},...projectFolders(checked.outline,emptyFolders).map(({name})=>({value:name,label:name.replaceAll("/"," / ")})),{value:NEW_FOLDER,label:"New folder…"}]} /></label>
      {/if}
      {#if !dialog.choose || dialog.choice===NEW_FOLDER}<label>Name <input required bind:value={dialog.name} placeholder="Checkout benchmark"/></label>
      <p class="dim">Use / for a folder inside another one.</p>{/if}
      {#if dialog.error}<p role="alert">{dialog.error}</p>{/if}
      <div class="actions"><button type="button" onclick={()=>folderDialog=null}>Cancel</button><button class="primary" disabled={dialog.busy}>{dialog.action}</button></div>
    </form>
  </dialog>
{/if}
{#if entitySection}
  <dialog class="preferences" use:openDialog oncancel={()=>{entitySection=null;entityError="";}}>
    <h2>Add to {entityFolder ? entityFolder.replaceAll("/", " / ") : entitySection}</h2>
    <form onsubmit={(e)=>{e.preventDefault();void submitEntity();}}>
      <label>Name <input bind:value={entityName} required /></label>
      {#if entityError}<p role="alert">{entityError}</p>{/if}
      <div class="actions"><button type="button" onclick={()=>{entitySection=null;entityError="";}}>Cancel</button><button class="primary" disabled={creatingEntity}>Create</button></div>
    </form>
  </dialog>
{:else if entityError}
  <dialog class="preferences" use:openDialog oncancel={closeEntityError}>
    <p role="alert">{entityError}</p>
    {#if unresolvedEntity}
      {@const {section,name,config} = unresolvedEntity}
      <div class="actions">
        <button onclick={closeEntityError}>Cancel</button>
        <button class="primary" disabled={creatingEntity} onclick={()=>void submitEntity(section,name,config)}>Create anyway</button>
      </div>
    {:else}<button onclick={closeEntityError}>Close</button>{/if}
  </dialog>
{/if}
{#if path && (flagsOpen || searchOpen)}
  <dialog class="project-tools" use:openDialog oncancel={()=>{flagsOpen=false;searchOpen=false;}}>
    <nav aria-label="Project tools" use:movableTools>
      <span class="tool-grip" aria-hidden="true" title="Drag to move">⠿</span>
      <button aria-pressed={flagsOpen} onclick={openFlags}>Flags</button>
      <button aria-pressed={searchOpen} onclick={findInCode}>Search / Replace</button>
      <button class="ghost close-tools" aria-label={flagsOpen ? "Close flags" : "Close project search"} onclick={()=>{flagsOpen=false;searchOpen=false;}}>×</button>
    </nav>
        {#if searchOpen}<ProjectSearch {revision} main={plan?.split("/").at(-1) ?? "breaktest.config.ts"} read={searchSources} jump={jumpMatch} apply={replaceFile} />{/if}
        {#if flagsOpen}<FlagPanel count={flagCount} onRemoveFlagged={previewFlagRemoval} searching={flagSearching} bind:sets={flagSets} results={flagResults} selectedKey={selected ? nodeKey(selected) : null} manual={flags.length} onStep={stepToFlag} onClearManual={() => (flags = [])} onClose={() => (flagsOpen = false)} />{/if}
    {#if flagsOpen && !removal && flagError}<p role="alert">{flagError}</p>{/if}
  </dialog>
  {#if flagsOpen && removal}
    <dialog class="project-tools removal" aria-labelledby="remove-flags-title" use:openDialog oncancel={e=>{e.preventDefault();if (!removingFlags) removal=null;}}>
      <h3 id="remove-flags-title">Remove flagged elements</h3>
      <p>Removing a parent also removes its children. Saving deletes recordings that have no remaining references.</p>
      <div class="actions">
        <button disabled={removingFlags} onclick={()=>removalKeys=removal!.rows.filter(r=>r.removable).map(r=>r.key)}>Select all</button>
        <button disabled={removingFlags} onclick={()=>removalKeys=[]}>Deselect all</button>
      </div>
      <div class="removal-list">
        {#each removal.rows as row (row.key)}
          <label><input type="checkbox" checked={selectedRemovalKeys.has(row.key)} disabled={!row.removable || removingFlags} onchange={e=>chooseRemoval(row,e.currentTarget.checked)}/>
            <span>{row.node.label}<small>{[row.node.file || (plan && nameOf(plan)), row.trail, row.node.kind].filter(Boolean).join(" · ")}{row.removable ? "" : " · Read-only"}</small></span>
          </label>
        {/each}
      </div>
      {#if flagError}<p role="alert">{flagError}</p>{/if}
      <div class="actions"><button disabled={removingFlags} onclick={()=>removal=null}>Cancel</button>
        <button class="danger" disabled={!removalKeys.length || removingFlags} onclick={removeFlagged}>Remove selected ({removalKeys.length})</button></div>
    </dialog>
  {/if}
{/if}

{#if extractorReview && extractorReview.file === activeFile}
  {#key extractorReview}
    <ExtractorReview {text} source={extractorReview.source} name={extractorReview.name} initial={extractorReview.initial} index={extractorReview.index}
      onApply={async (before, after) => {
        if (!extractorReview || extractorReview.file !== activeFile || before !== text) throw new Error("The file changed. Review the matches again.");
        await showEdit(after, null);
      }} onClose={finishExtractorReview}/>
  {/key}
{/if}
{#if validationOpen && !validationDetached && path}
  <ValidationPanel onClose={closeValidation} onFocus={preselectTarget}>
    <ValidationView bind:this={validationView} state={validation} details={validationDetails} api={api ?? null} send={handleCommand} initialPick={pickIn(validation, validationPick)} onRequestEdit={editFromPanel} search={searchValidation}>
      {#snippet controls()}
        <span title={canDetach ? "Move the validation into a window of its own" : "A window of its own needs the desktop app: the browser preview has only this panel"}><button onclick={detach} disabled={!canDetach}>Detach</button></span>
        <button class="ghost" onclick={closeValidation} aria-label="Hide the validation window" title="Hide (Esc). Validate reopens this window.">×</button>
      {/snippet}
    </ValidationView>
  </ValidationPanel>
{/if}

{#if allowanceSteps}<Palette commands={allowanceSteps} placeholder="Insert the browser error rule before which step?" onClose={() => allowanceSteps = null} />{/if}
{#if quickOpen}<Palette commands={fileChoices} placeholder="Open a project file…" onClose={() => quickOpen = false} />{/if}
{#if palette}<Palette {commands} onClose={() => (palette = false)} />{/if}

{#if importing && ready && api}
  <HarWizard
    {api}
    onCurl={plan ? async (source) => {
      const target = selected && canInsert(selected) ? selected : checked.outline.find(n => n.kind === "flow" && n.file === activeFile) ?? checked.outline.find(n => n.kind === "flow");
      if (!target) throw new Error("Add a flow before importing requests.");
      const result = await invoke<{calls:string[];notes:string[]}>("curl_requests",{text:source,plan});
      await queued(async () => {
        await editIn(target.file ?? "", target);
        const edit = addTypeScriptStep(text,outlineText!,target,"request",tsContainer(target) ? "inside" : "after",result.calls);
        await showStep(edit,target,"request");
      });
      importing = false;
      notes = result.notes;
      message = `Imported ${result.calls.length} request(s) into ${target.label}`;
    } : undefined}
    onJmx={openJmx}
    onPack={(file) => { void openPath(file); }}
    initial={importFrom}
    newProject={importing === "new-project"}
    k6Project={plan}
    project={root ? plan : null}
    flows={checked.outline.filter((n) => n.kind === "flow").map((n) => n.detail)}
    beforeImport={async () => !dirty || !!(await save())}
    onClose={closeImport}
    onImported={async (imported, importNotes, details) => {
      const functions = details && "file" in details ? details : null;
      closeImport();
      // A new flow of the open project (a module its breaktest.config.ts imports): read the
      // project again and show the flow.
      const file = functions ? functions.file : fileOf(imported);
      if (file && plan) {
        await openPath(plan);
        const node = checked.outline.find((n) => n.file === file && n.kind === "flow") ?? checked.outline.find((n) => n.file === file);
        if (node) await select(node);
      } else {
        await openPath(imported);
      }
      await collapseFlows();
      // Request functions (an OpenAPI document) bring no flow or profile: the starter's stay.
      if (!functions) await offerStarterRemoval();
      draftError = "";
      k6Result = details && "k6" in details && details.project === plan && importNotes.length
        ? { source: details.k6, project: details.project, tests: details.tests, module: imported, notes: importNotes } : null;
      notes = importNotes;
    }}
  />
{/if}

{#if recordingsOpen && api && plan}<Recordings {api} {plan} buffers={currentBuffers} {text} fileName={activeFile || plan.replace(/^.*[\\/]/, "")} onEdit={changed} onClose={() => (recordingsOpen = false)} />{/if}
{#if rulesOpen && ready && api}<CorrelationRules {api} project={root} onClose={() => (rulesOpen = false)} />{/if}

{#if neoLoadChoice}
  {@const count = neoLoadChoice.available}
  <dialog class="preferences neo-choice" use:openDialog aria-labelledby="neo-title" oncancel={() => neoLoadChoice = null}>
    <h3 id="neo-title">Import NeoLoad project</h3>
    <p class="neo-file" title={neoLoadChoice.source}>{neoLoadChoice.source.split(/[\\/]/).pop()}</p>
    <div aria-live="polite">
      {#if neoLoadChoice.error !== undefined}
        <p>Couldn’t check saved runs. You can still import the project without results.</p>
        <p class="dim">{neoLoadChoice.error}</p>
      {:else if count === undefined}
        <ImportProgress update={["Checking saved test runs", ...(neoLoadChoice.progress ?? [0, 0])]} />
      {:else if count === 0}
        <p>{neoLoadChoice.skipped ? "No saved test runs could be read." : "This project has no saved test runs."}</p>
      {:else}
        <label class="neo-option">
          <input type="checkbox" bind:checked={neoLoadChoice.include} aria-describedby="neo-note" />
          <span>Also import results from {count.toLocaleString()} {count === 1 ? "test run" : "test runs"}</span>
          <span id="neo-note" class="dim">Each run is saved separately. Request timings and percentiles are estimates. Original error files may contain sensitive headers, bodies and screenshots.</span>
        </label>
      {/if}
      {#if neoLoadChoice.skipped}
        <p class="dim">{neoLoadChoice.skipped} {neoLoadChoice.skipped === 1 ? "run is" : "runs are"} incomplete or unsupported.</p>
      {/if}
    </div>
    <div class="actions">
      <button onclick={() => neoLoadChoice = null}>Cancel</button>
      <button class="primary" onclick={importNeoLoad} disabled={count === undefined && neoLoadChoice.error === undefined}>{neoLoadChoice.include ? "Import project and results" : "Import project"}</button>
    </div>
  </dialog>
{/if}

{#if jmxImport}
  {@const name = jmxImport.source.split(/[\\/]/).pop() || "the JMX"}
  <div class="backdrop">
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="sheet jmx-report" role={jmxImport.phase === "failed" ? "alertdialog" : "dialog"} tabindex="-1" aria-labelledby="jmx-import-title" aria-busy={jmxImport.phase === "converting"} onclick={(event) => event.stopPropagation()}>
      {#if jmxImport.phase === "converting"}
        <h3 id="jmx-import-title">Converting {name}…</h3>
        <ImportProgress update={conversionProgress} />
      {:else}
        <h3 id="jmx-import-title">Could not open {name}</h3>
        <pre class="jmx-error">{jmxImport.error}</pre>
        <div class="sheet-actions"><button class="primary" onclick={() => (jmxImport = null)}>OK</button></div>
      {/if}
    </div>
  </div>
{/if}

{#if packToOpen && api}
  <OpenPack
    {api}
    archive={packToOpen}
    beforeOpen={async () => !dirty || !!(await save())}
    onOpen={async (unpacked) => {
      packToOpen = null;
      const config = unpacked.config.replaceAll("\\", "/");
      await openPath(config);
      // openPath shows its own failures in the status line.
      if (plan === config) { notesTitle = "Project unpacked"; notes = unpackNotes(unpacked); }
    }}
    onClose={() => (packToOpen = null)}
  />
{/if}

{#if exportOpen && api && plan}
  <ExportPack {api} {plan} folder={base} beforeExport={async () => !dirty || !!(await save())} onClose={() => (exportOpen = false)} />
{/if}

{#if singleFileOpen && api && plan && editorProject}
  <ExportSingleFile {api} {plan} folder={base} sources={projectSources} onClose={() => { singleFileOpen = false; void refreshFiles(); }} />
{/if}

{#if saveAsOpen && api && plan}
  <SaveAs {api} {plan} folder={base} buffers={() => unsavedBuffers(path, text, savedText, others)} onSaved={savedAs} onClose={() => (saveAsOpen = false)} />
{/if}

{#if jmx && jmxOpen}
  <ImportReport
    imported={jmx}
    {translations}
    bind:translator
    {chatAgents}
    {agents}
    {agentName}
    translatable={translatable()}
    canGo={(note) => !!noteTarget(checked.outline, note.path)}
    onGo={goToNote}
    onTranslate={translateEntries}
    onTranslateAll={translateImportInChat}
    onFinishImport={() => jmx && finishImport(jmx.path, reportPrompt(jmx))}
    drafting={draftingImport}
    {draftError}
    onClose={() => { jmxOpen = false; draftError = ""; }}
  />
{/if}

{#if saveConflict}
  {#key saveConflict}<SaveConflictDialog conflict={saveConflict.conflict} answer={saveConflict.answer} />{/key}
{/if}
{#if closingStudio}<CloseStudio session={generators} onCancel={() => closingStudio = false}/>{/if}
<ConfirmDialog confirmation={appConfirmation} />
{#if tracePrompts.length}
  {#key tracePrompts[0]}
    {@const reply = tracePrompts[0]}
    <TraceparentDialog {reply} onDone={() => dismissTrace(reply)} />
  {/key}
{/if}
{#if starterOffer}
  <div class="backdrop">
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="sheet starter-offer" role="dialog" tabindex="-1" aria-labelledby="starter-offer-title" onclick={(event) => event.stopPropagation()} onkeydown={(event) => { if (event.key === "Escape") void answerStarter(false); }}>
      <h3 id="starter-offer-title">Remove the starter example?</h3>
      <p class="dim">The project still has the example New Project created, unchanged. Undo brings it back.</p>
      {#each starterOffer.items as item (item.node.kind)}
        <label class="starter-item">
          <input type="checkbox" checked={!item.keep} onchange={(event) => (item.keep = !event.currentTarget.checked)} />
          {#if item.node.kind === "flow"}<span><strong>{item.node.label}</strong> flow <span class="dim">— {item.node.file}, and the smoke test that runs it</span></span>
          {:else}<span><strong>{item.node.label}</strong> profile <span class="dim">— the starter's default profile</span></span>{/if}
        </label>
      {/each}
      <div class="sheet-actions">
        <button onclick={() => answerStarter(false)}>Keep</button>
        <button class="primary" onclick={() => answerStarter(true)} disabled={starterOffer.items.every((item) => item.keep)}>Remove</button>
      </div>
    </div>
  </div>
{/if}

{#if translateFailure}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (translateFailure = null)}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="sheet jmx-report" role="alertdialog" tabindex="-1" aria-labelledby="translate-failure-title" onclick={(event) => event.stopPropagation()}>
      <h3 id="translate-failure-title">{translateFailure.title}</h3>
      <p class="dim">Nothing was written. The marker and the original script are as they were; the agent's reply is below, to copy from.</p>
      <pre class="jmx-error">{translateFailure.error}</pre>
      <div class="sheet-actions"><button class="primary" onclick={() => (translateFailure = null)}>OK</button></div>
    </div>
  </div>
{/if}

{#if notes.length}
  <div class="backdrop">
    <div class="sheet">
      <h3>{notesTitle}</h3>
      <ul class="notes">
        {#each notes as note}<li>{note}</li>{/each}
      </ul>
      {#if draftError}<p class="bad" role="alert">{draftError}</p>{/if}
      <div class="sheet-actions import-actions">
        {#if k6Result && k6Draft}
          <button onclick={() => k6Result && k6Draft && finishImport(k6Result.project, k6Draft)} disabled={!chatAgents.length || draftingImport}
            title={chatAgents.length ? "Review the generated prompt in Chat before sending" : "Connect a coding agent to use Chat"}>Ask Chat to finish import</button>
        {/if}
        <button class="primary" onclick={dismissNotes}>OK</button>
      </div>
    </div>
  </div>
{/if}

{#if info}
  <!-- Escape and Close provide keyboard equivalents for backdrop dismissal. -->
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <dialog bind:this={infoDialog} class="sheet info" class:license={info === "license"} use:openDialog
    aria-labelledby="info-title" oncancel={e => { e.preventDefault(); closeInfo(); }} onclick={dismissInfoBackdrop}>
    {#if info === "license"}
      <h2 id="info-title" tabindex="-1">Apache License 2.0</h2>
      <p>BreakTest Studio and the CLI are free and open source.</p>
      <!-- The scrollable license needs keyboard focus for Page Up and Page Down. -->
      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <pre tabindex="0" aria-label="Full Apache License 2.0">{licenseText}</pre>
      <p class="assistance">Need help writing scripts or running load tests at scale?
        <button onclick={() => showInfo("support")}>Ask Breaking IT</button>
      </p>
    {:else}
      <h2 id="info-title" tabindex="-1">Performance testing with Breaking IT</h2>
      <p>Planning a launch or tracking down slow requests? Breaking IT can help you write test scripts, run load tests at scale and pinpoint bottlenecks in the results.</p>
      <p>BreakTest is free and open source. Professional help is optional.</p>
      <div class="contact">
        <a class="contact-action" href={helpLinks.contact} target="_blank" rel="noopener noreferrer" onclick={e => openHelpLink(e, "contact")}>Contact Breaking IT ↗</a>
        <a href={helpLinks.email} onclick={e => openHelpLink(e, "email")}>info@breakingit.nl</a>
      </div>
    {/if}
    {#if linkError}<p class="bad" role="alert">{linkError}</p>{/if}
    <div class="sheet-actions">
      <a href={helpLinks.breaktest} target="_blank" rel="noopener noreferrer" onclick={e => openHelpLink(e, "breaktest")}>breaktest.io ↗</a>
      <a href={helpLinks.breakingIT} target="_blank" rel="noopener noreferrer" onclick={e => openHelpLink(e, "breakingIT")}>www.breakingit.nl ↗</a>
      <button onclick={closeInfo}>Close</button>
    </div>
  </dialog>
{/if}

{#if help}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="backdrop" onclick={() => (help = false)}>
    <div class="sheet">
      <h3>Keyboard shortcuts</h3>
      <dl>
        {#each [["Command palette, go to any step", `${mod}K`], ["Validate", `${mod}↵`], ["Run", `${mod}R`], ["Stop", `${mod}.`], ["Ask Agent about code or a plan element", `${mod}J`], ["Switch UI / Code", `${mod}E`], ["Save", `${mod}S`], ["Save all", `${mod}⌥S`], ["Save as", `${mod}⇧S`], ["Open plan", `${mod}O`], ["Import", `${mod}I`], ["Import JMX", `${mod}⇧I`], ["Go to Definition", "F12"], ["Find in code", `${mod}F`], ["This list", "?"]] as [what, keys]}
          <dt>{what}</dt>
          <dd><kbd>{keys}</kbd></dd>
        {/each}
      </dl>
    </div>
  </div>
{/if}

<style>
  .project-tools { width: min(580px, 90vw); max-height: 80vh; padding: 16px; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 10px; }
  .project-tools::backdrop { background: #0007; }
  .removal h3 {margin-top:0}
  .removal-list {margin:12px 0;max-height:45vh;overflow:auto;border-block:1px solid var(--line)}
  .removal-list label {display:flex;align-items:center;gap:10px;padding:7px}
  .removal-list small {display:block;color:var(--dim)}
  .tool-grip { color:var(--dim); font-size:18px; }
  .project-tools nav { cursor:grab; user-select:none; touch-action:none; display:flex; align-items:center; gap:6px; padding-bottom:12px; margin-bottom:14px; border-bottom:1px solid var(--line); }
  .project-tools nav:active { cursor:grabbing; }
  .project-tools nav button[aria-pressed="true"] { background:var(--select); border-color:var(--accent); color:var(--accent); }
  .project-tools .close-tools { margin-left:auto; font-size:18px; line-height:1; }


  .app {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: 44px minmax(0, 1fr) 26px;
  }

  .workspace-shell { display:contents }
  .workspace-shell[hidden] { display:none }
  .run-screen { min-height:0; overflow:auto; background:var(--panel) }
  .modes.sections { display:grid; grid-template-columns:70px 60px 70px; }
  .modes.sections button { position:relative; display:grid; place-items:center; padding-inline:0; white-space:nowrap; }
  .sections .active-run::after { content:""; position:absolute; right:6px; width:5px; height:5px; border-radius:50%; background:var(--accent); }
  .test-choice { display:grid; grid-template-columns:minmax(0,1fr) auto; gap:5px 8px; margin:14px 0; align-items:center; }
  .test-choice label, .test-choice small { grid-column:1/-1; }
  .bar-actions { max-width:100%; overflow-x:auto; scrollbar-width:none; }
  .bar-actions > * { flex-shrink:0; }
  .finalising { display:inline-flex; align-items:center; gap:6px; font-size:12px; color:var(--dim); }
  .finalising::before { content:""; width:10px; height:10px; border:2px solid var(--line); border-top-color:var(--accent); border-radius:50%; animation:finalise-spin .8s linear infinite; }
  @keyframes finalise-spin { to { transform:rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .finalising::before { animation:none; } }
  .preferences.command-preview { width:min(620px,90vw); box-sizing:border-box; }
  .command-preview textarea { width:100%; box-sizing:border-box; font:13px/1.5 var(--mono); }
  .distributed-summary {padding:8px 18px 0;border-bottom:1px solid var(--line);max-height:35%;overflow:auto}
  .distributed-summary span {margin-left:12px;color:var(--warn)}
  .distributed-summary [role=alert] {color:var(--bad)}
  .run-screen.dashboard {display:flex;flex-direction:column}
  .dashboard :global(.results) {flex:1;min-height:0}
  .run-setup { max-width:740px; margin:32px auto; padding:0 20px }
  .command-link { display:block; margin:6px auto 0; padding:4px 6px; font-size:12px; background:transparent; border:0; color:var(--accent); text-decoration:underline; text-underline-offset:2px; }
  .command-link:hover:not(:disabled) { background:transparent; color:var(--text); }
  .start-test {
    width:100%; min-height:44px; margin-top:6px; justify-content:center; gap:10px;
    border-radius:8px; font-size:15px; font-weight:700;
  }
  .start-test:not(:disabled) {
    background:linear-gradient(170deg,color-mix(in srgb,var(--button, var(--accent)) 94%,white),var(--button, var(--accent)));
    box-shadow:0 2px 6px color-mix(in srgb,var(--button, var(--accent)) 22%,transparent);
  }
  .start-test:hover:not(:disabled) { box-shadow:0 3px 10px color-mix(in srgb,var(--button, var(--accent)) 36%,transparent); }
  .start-test:active:not(:disabled) { box-shadow:inset 0 2px 3px #0002; }
  .play-icon { width:12px; height:14px; background:currentColor; clip-path:polygon(0 0,100% 50%,0 100%); }
  .run-setup textarea { font:inherit; color:var(--text); background:var(--bg); border:1px solid var(--line); border-radius:6px; padding:5px 8px; }
  .run-setup h1 {font-size:1.45rem}
  .run-setup > label {display:grid;gap:5px;margin:14px 0}
  .run-setup input:not([type=checkbox]),.run-setup :global(.dropdown),.run-setup textarea {width:100%;padding:7px;box-sizing:border-box}
  .preferences { width:min(440px,90vw); padding:20px; background:var(--panel); color:var(--text); border:1px solid var(--line); border-radius:10px }
  .preferences label { display:grid; gap:5px; margin:12px 0 6px }
  .preferences input,.preferences :global(.dropdown) { width:100%; box-sizing:border-box; padding:7px }
  .preferences .crosshair-option { display:flex; align-items:center; gap:8px }
  .preferences .crosshair-option input { width:auto }
  .preferences .update-now { display:flex; gap:8px; flex-wrap:wrap }
  .update { color:var(--accent); font-weight:600 }
  .preferences fieldset { margin:14px 0; border:1px solid var(--line) }
  .preferences .actions { display:flex; justify-content:flex-end; gap:8px; margin-top:16px }
  .neo-choice { overflow-wrap: anywhere; }
  .neo-choice h3 { margin: 0 0 6px; }
  .neo-choice .neo-file { margin: 0 0 16px; padding-bottom: 14px; border-bottom: 1px solid var(--line); }
  .neo-choice .neo-option { grid-template-columns: auto minmax(0, 1fr); align-items: start; gap: 6px 9px; cursor: pointer; }
  .neo-choice .neo-option input { width: auto; margin: 3px 0 0; padding: 0; }
  .neo-choice .neo-option .dim { grid-column: 2; }
  .neo-choice .dim { font-size: 13px; line-height: 1.5; }
  .preferences::backdrop { background:#0006 }
  .studio-settings { width:min(560px,90vw); box-sizing:border-box; }
  .studio-settings h2 { margin:0 0 10px; }
  .settings-tabs { display:flex; gap:2px; overflow-x:auto; border-bottom:1px solid var(--line); }
  .settings-tabs button { flex:none; padding:8px 12px; border:0; border-bottom:2px solid transparent; border-radius:0; background:transparent; color:var(--dim); font-weight:600; }
  .settings-tabs button:hover { background:var(--raised); color:var(--text); }
  .settings-tabs button[aria-selected=true] { border-bottom-color:var(--accent); color:var(--accent); }
  .settings-tabs button:focus-visible { outline-offset:-3px; }
  /* One height for every group, so the dialog does not jump between them. */
  .settings-panel { height:min(360px,55vh); overflow:auto; padding:2px 2px 0; }
  .settings-panel .with-button { display:grid; grid-template-columns:minmax(0,1fr) auto; gap:8px; }
  .settings-panel .date-time { display:grid; grid-template-columns:1fr 1fr; gap:0 12px; }
  .settings-panel .browser-settings { margin-top:12px; }
  .validation-actions { display: inline-flex; align-items: stretch; gap: 4px; flex-shrink: 0; }
  .validation-actions button { display: inline-flex; align-items: center; gap: 4px; white-space: nowrap; }


  .project-identity, .bar-actions { display:flex; align-items:center; gap:8px; min-width:0; white-space:nowrap; }
  .project-identity { overflow:hidden; }
  .project-identity span { overflow:hidden; text-overflow:ellipsis; }
  .bar-actions { grid-column:3; justify-self:end; }
  .bar {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: minmax(0,1fr) auto minmax(0,1fr);
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }



  .product {
    letter-spacing: 0.01em;
  }

  .plan {
    margin-left: 10px;
    font-weight: 600;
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
  .file-preview { display: flex; flex-direction: column; }
  .file-preview > :global(.code-editor) { flex: 1; min-height: 0; height: auto; }
  .preview-bar { flex: none; display: flex; flex-wrap: wrap; align-items: center; gap: 6px 12px; margin: 0; padding: 6px 10px; border-bottom: 1px solid var(--line); font-size: 12px; color: var(--dim); }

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
  .jmx-report p { margin: 0 0 8px; }
  .jmx-error { white-space: pre-wrap; overflow-wrap: anywhere; margin: 0 0 8px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--raised); color: var(--bad); font-size: 12px; user-select: text; }
  .resources, .info .sheet-actions, .contact { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 16px; }
  .resources { margin-top: 12px; justify-content: center; font-size: 12px; }
  .resources button { padding: 0; border: 0; background: none; font: inherit; }
  .resources button, .resources a, .info a { color: var(--accent); text-decoration: none; cursor: pointer; }
  .resources button:hover, .resources a:hover, .info a:hover { text-decoration: underline; text-underline-offset: 3px; }
  .info { width: min(480px, 90vw); color: var(--text); user-select: text; }
  .info::backdrop { background: #0008; }
  .info h2 { margin: 0 0 12px; font-size: 18px; }
  .info p { line-height: 1.55; margin: 8px 0; overflow-wrap: anywhere; }
  .contact { margin: 18px 0; }
  .info .contact-action { background: var(--select); border: 1px solid var(--accent); border-radius: 6px; padding: 7px 12px; font-weight: 600; }
  .info .sheet-actions { border-top: 1px solid var(--line); padding-top: 12px; font-size: 12px; }
  .info .sheet-actions button { margin-left: auto; }
  .info.license { width: min(720px, calc(100vw - 48px)); }
  .license pre { max-height: min(580px, 100vh - 260px); overflow: auto; margin: 14px 0; padding: 12px; background: var(--bg); border-radius: 6px; white-space: pre-wrap; font: 12px/1.5 var(--mono); }
  .assistance button { margin-left: 4px; color: var(--accent); }
  .sheet-actions { display: flex; justify-content: flex-end; margin-top: 12px; }
  .starter-offer { width: min(460px, calc(100vw - 48px)); }
  .starter-offer p { margin: 0 0 12px; font-size: 12.5px; }
  .starter-item { display: flex; gap: 8px; align-items: baseline; margin: 0 0 8px; font-size: 13px; }
  .starter-offer .sheet-actions, .import-actions { gap: 8px; }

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
