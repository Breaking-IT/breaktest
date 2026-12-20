<script lang="ts">
  import RecorderRequests from "./RecorderRequests.svelte";
  import Dropdown from "./Dropdown.svelte";
  // Import a HAR recording: with a project open it becomes a new flow of that project (never a
  // new project); with none, a new project. Choose the file, the hosts, and how to shape it. Or
  // paste curl commands ("Copy as cURL"), which become a new project in one step.
  import { loadRecorderSettings } from "./recorder-settings";
  import { onDestroy } from "svelte";
  import chromeIcon from "../assets/import/chrome.png";
  import edgeIcon from "../assets/import/edge.png";
  import firefoxIcon from "../assets/import/firefox.png";
  import gatlingIcon from "../assets/import/gatling.png";
  import k6Icon from "../assets/import/k6.svg";
  import jmeterIcon from "../assets/import/jmeter.png";
  import neoloadIcon from "../assets/import/neoload.png";
  import openapiIcon from "../assets/import/openapi.svg";
  import playwrightIcon from "../assets/import/playwright.svg";
  import stores from "./recorder-stores.json";
  import { invoke, isTauri } from "@tauri-apps/api/core";
  import { groupHosts, groupSelection } from "./host-groups";
  import { countCurl, curlPlanName, looksLikeCurl } from "./curl-paste";
  import ImportProgress from "./ImportProgress.svelte";
  import type { Backend, ImportListener, ImportUpdate, CorrelationProposal, HarAnalysis, HarOptions } from "./backend";
  import { alwaysApplied, correlationChoice, groupProposals, groupState, setGroup } from "./correlation-review";
  import { flowIdFor, httpFlowId, projectFlowFile, takenFlowIds } from "./app-menu";
  import { DEFAULT_THINK_NAMES, thinkChoice, thinkOffered, thinkProblem } from "./think-time";

  let { api, initial = null, project = null, k6Project = null, newProject = false, flows = [], beforeImport, onCurl, onJmx, onPack, onClose, onImported }: {
    api: Backend;
    initial?: string | null;
    /** The open project's manifest or configuration: the recording becomes a new flow of it. */
    project?: string | null;
    k6Project?: string | null;
    newProject?: boolean;
    /** The project's flows (outline details), whose ids a new flow cannot take. */
    flows?: string[];
    /** Saves the open project before the import changes its files; false stops the import. */
    beforeImport?: () => Promise<boolean>;
    onCurl?: (source: string) => Promise<void>;
    onJmx: (source: string, neoLoad?: boolean) => Promise<void>;
    /** Opens a packed project as a project of its own (unpacked), when no project is open. */
    onPack?: (source: string) => void;
    onClose: () => void;
    /** OpenAPI identifies the first request module. k6 supplies the source and imported tests for Chat. */
    onImported: (path: string, notes: string[], details?: { file: string | null } | { k6: string; project: string; tests: string[] }) => void;
  } = $props();
  const projectRoot = $derived(project ? project.replace(/[\\/][^\\/]*$/, "") : null);
  let flowId = $state("");
  const browsers = [
    { key: "Chrome Web Store", name: "Chrome", icon: chromeIcon },
    { key: "Microsoft Edge Add-ons", name: "Edge", icon: edgeIcon },
    { key: "Firefox Add-ons", name: "Firefox", icon: firefoxIcon },
  ] as const;
  let separatePreflights = $state(false);
  let includeSecHeaders = $state(true);
  let recordIds = $state(true);

  let expanded = $state<Record<string, boolean>>({});
  let step = $state(1);
  let harPath = $state<string | null>(null);
  let analysis = $state<HarAnalysis | null>(null);
  const hostGroups = $derived(groupHosts(analysis?.hosts ?? []));
  let problem = $state("");
  let busy = $state(false);
  let progress = $state<ImportUpdate | null>(null);
  let attempt = 0;
  async function track<T>(stage: string, task: (notify: ImportListener) => Promise<T>): Promise<T> {
    const current = ++attempt;
    progress = [stage, 0, 0];
    try {
      return await task(update => {
        if (current === attempt && progress) progress = update;
      });
    } finally {
      if (current === attempt) progress = null;
    }
  }

  let hosts = $state<Record<string, boolean>>({});
  const origins = $derived(analysis?.origins ?? []);
  const selectedOrigins = $derived(origins.filter(([host]) => hosts[host]).map(([, origin]) => origin));
  let sourceChoice = $state("");
  let baseChoice = $state<string | null>(null);
  let customBase = $state("");
  const recordedOrigin = $derived(selectedOrigins.includes(sourceChoice) ? sourceChoice : selectedOrigins[0]);
  const baseSelection = $derived(baseChoice ?? recordedOrigin);
  const baseUrl = $derived(baseSelection === "custom" ? customBase : baseSelection);

  function selectBase(choice: string) {
    if (choice === "custom") {
      sourceChoice = recordedOrigin;
      if (!customBase) customBase = baseUrl || recordedOrigin || "";
    }
    if (selectedOrigins.includes(choice)) sourceChoice = choice;
    baseChoice = choice;
  }
  const baseProblem = $derived.by(() => {
    if (baseSelection !== "custom") return "";
    try {
      const url = new URL(baseUrl ?? "");
      if (/^https?:\/\//i.test(baseUrl ?? "") && !url.username && !url.password && !url.search && !url.hash) return "";
    } catch { /* Show the same hint for incomplete input. */ }
    return "Enter an HTTP or HTTPS base URL without credentials, a query, or a fragment.";
  });
  let ignoreErrors = $state(true);
  let addIndex = $state(false);
  let idleSeconds = $state(4);
  let delay = $state<"asRecorded" | "fixed" | "random" | "gaussian" | "none">("asRecorded");
  let percent = $state(50);
  let fixedMs = $state(1000);
  let minMs = $state(5000);
  let maxMs = $state(25000);
  // Think time as profile variables instead of numbers in every transaction.
  let thinkOn = $state(false);
  let thinkNames = $state({ ...DEFAULT_THINK_NAMES });
  let uploads = $state<"saveFiles" | "referenceOnly" | "recordedBody">("saveFiles");
  let out = $state("");

  // Step 4: correlations proposed for the chosen hosts, switched on or off one by one.
  let proposals = $state<CorrelationProposal[]>([]);
  let chosenCorrelations = $state<Record<string, boolean>>({});
  let ruleFiles = $state<string[]>([]);
  let proposing = $state(false);
  const proposalGroups = $derived(groupProposals(proposals));

  // A HAR made of a browser validation ("Save as HTTP flow"): it starts at the hosts, and its
  // inputs come back as input data.
  const fromValidation = $derived(analysis?.source === "validation");
  const inputs = $derived(analysis?.inputs ?? []);
  const noRecordedPauses = $derived(fromValidation && analysis?.recordedThinkTime === false);
  const inputSummary = $derived.by(() => {
    const count = (source: string) => new Set(inputs.filter((i) => i.source === source).map((i) => i.name)).size;
    const parts = [[count("variables"), "variable"], [count("data"), "data column"], [count("secret"), "secret"]]
      .filter(([n]) => n)
      .map(([n, what]) => `${n} ${what}${n === 1 ? "" : "s"}`);
    return parts.length ? `Input data of the browser flow (${parts.join(", ")}) is put back as variables. Review it in the next step.` : "";
  });

  function baseOptions(): HarOptions {
    return {
      name: fromValidation ? `${analysis?.flowName ?? analysis?.flowId ?? "Flow"} (HTTP)` : fileName.replace(/\.har$/i, ""),
      hosts: analysis && chosen.length === analysis.hosts.length ? null : chosen,
      ignoreErrors,
      addIndex,
      idleSeconds,
      delay: delay === "asRecorded" ? { mode: delay, percent } : delay === "fixed" ? { mode: delay, ms: fixedMs } : delay === "none" ? { mode: delay } : { mode: delay, minMs, maxMs },
      thinkVariables: thinkChoice(delay, thinkOn, thinkNames),
      uploads,
      correlation: correlationChoice(proposals, chosenCorrelations, ruleFiles),
      recordedOrigin: baseUrl?.trim() ? recordedOrigin : undefined,
      baseUrl: baseUrl?.trim(),
      includeSecHeaders,
      separatePreflights,
      recordIds,
    };
  }

  async function propose() {
    if (!harPath) return;
    proposing = true;
    problem = "";
    try {
      proposals = await api.harCorrelations(harPath, { ...baseOptions(), correlation: correlationChoice([], {}, ruleFiles) });
      chosenCorrelations = Object.fromEntries(proposals.map((p) => [p.id, chosenCorrelations[p.id] ?? p.enabled]));
    } catch (error) {
      proposals = [];
      problem = String(error);
    }
    proposing = false;
  }

  async function addRules() {
    const picked = await api.pickRules();
    if (picked && !ruleFiles.includes(picked)) {
      ruleFiles = [...ruleFiles, picked];
      await propose();
    }
  }

  async function next() {
    if (step === 2 && sourceChoice && !selectedOrigins.includes(sourceChoice)) {
      sourceChoice = "";
      if (baseChoice !== "") baseChoice = null;
      customBase = "";
    }
    step += 1;
    if (step === 4) await propose();
  }

  let source = $state<"har" | "jmx" | "neoload" | "gatling" | "k6" | "playwright" | "openapi" | "btz" | "curl" | "record">("har");

  const pickers = {
    jmx: { label: "JMX file", pick: () => api.pickJmx() },
    neoload: { label: "NeoLoad project", pick: () => api.pickNeoLoad() },
    gatling: { label: "Gatling project", pick: () => api.pickFolder(undefined, "Choose Gatling project") },
    k6: { label: "k6 script", pick: () => api.pickK6() },
    playwright: { label: "Playwright test", pick: () => api.pickPlaywright() },
    openapi: { label: "OpenAPI file", pick: () => api.pickOpenApi() },
    btz: { label: "packed project", pick: () => api.pickPack() },
  };
  type Picker = keyof typeof pickers;
  let paths = $state<Partial<Record<Picker, string>>>({});
  let k6Text = $state("");
  let playwrightText = $state("");
  async function chooseSource(kind: Picker) {
    busy = true;
    problem = "";
    try {
      const picked = await pickers[kind].pick();
      if (!picked) return;
      paths[kind] = picked;
      if (kind === "k6") k6Text = "";
      if (kind === "playwright") playwrightText = "";
      if (kind === "openapi") { openapiUrl = ""; openapiText = ""; }
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  async function importK6() {
    busy = true;
    problem = "";
    try {
      if (!k6Project) return;
      if (beforeImport && !(await beforeImport())) return;
      const file = paths.k6;
      if (!file && !k6Text.trim()) return;
      const source = file ? { path: file } : { text: k6Text };
      const project = k6Project;
      const result = await track("Reading k6 script", notify => api.k6Import(source, project, notify));
      onImported(result.path, result.notes, file ? { k6: file, project, tests: result.tests } : undefined);
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  async function importPlaywright() {
    busy = true;
    problem = "";
    try {
      if (!k6Project) return;
      if (beforeImport && !(await beforeImport())) return;
      const from = playwrightText.trim() ? { text: playwrightText } : { path: paths.playwright };
      const result = await track("Reading Playwright test", notify => api.playwrightImport(from, k6Project, notify));
      onImported(result.path, result.notes);
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  let openapiUrl = $state("");
  let openapiText = $state("");
  const openapiAddress = $derived(/^https?:\/\/\S+$/i.test(openapiUrl.trim()) ? openapiUrl.trim() : "");
  const openapiSource = $derived(openapiText.trim() ? { text: openapiText }
    : openapiAddress ? { path: openapiAddress } : paths.openapi ? { path: paths.openapi } : null);
  async function importOpenApi() {
    const document = openapiSource;
    if (!document || busy) return;
    busy = true;
    problem = "";
    try {
      const needsFolder = !project && !paths.openapi;
      const folder = needsFolder ? await api.pickFolder(undefined, "Folder for the new project") : undefined;
      if (needsFolder && !folder) return;
      if (project && beforeImport && !(await beforeImport())) return;
      const result = await track("Reading OpenAPI document", notify => api.openapiImport(document, project ?? undefined, folder ?? undefined, notify));
      onImported(result.path, result.notes, { file: result.module });
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  // A packed project (.btz, Export pack or `bt pack`): its modules, data files, tests and
  // profiles are added to the open project; without one, it is unpacked and opened.
  async function importPack() {
    busy = true;
    problem = "";
    try {
      const file = paths.btz;
      if (!file) return;
      if (!project) { onClose(); onPack?.(file); return; }
      if (beforeImport && !(await beforeImport())) return;
      const result = await track("Adding packed project", () => api.packImport(file, project));
      onImported(result.path, result.notes);
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  async function continueProject(kind: "jmx" | "neoload" | "gatling") {
    const file = paths[kind];
    if (!file) return;
    onClose();
    await onJmx(file, kind === "neoload");
  }

  async function openStore(event: MouseEvent, store: string) {
    if (!isTauri()) return;
    event.preventDefault();
    try { await invoke("open_recorder_store", { store }); }
    catch (error) { problem = String(error); }
  }

  // Recording through the proxy: markers start transactions; stopping continues as a HAR import.
  let listenAddress = $state("127.0.0.1");
  let interfaces = $state<{ name: string; address: string }[]>([]);
  let interfaceError = $state("");
  $effect(() => {
    if (source !== "record") return;
    let active = true;
    interfaceError = "";
    api.recordInterfaces().then(rows => {
      if (!active) return;
      interfaces = rows;
      if (listenAddress !== "0.0.0.0" && !rows.some(i => i.address === listenAddress)) {
        listenAddress = "127.0.0.1";
      }
    }).catch(error => {
      if (active) interfaceError = String(error);
    });
    return () => { active = false; };
  });
  const listenOptions = $derived([
    { value: "127.0.0.1", label: "Localhost (127.0.0.1)" },
    ...interfaces.filter(i => i.address !== "127.0.0.1" && i.address !== "0.0.0.0")
      .map(i => ({ value: i.address, label: `${i.name} (${i.address})` })),
    { value: "0.0.0.0", label: "All IPv4 interfaces (0.0.0.0)" },
  ]);
  let proxyExpanded = $state(false);
  let recordPort = $state(8888);
  let recordInclude = $state("");
  let recordExclude = $state("");
  let recordingAt = $state<{ address: string; caPath: string } | null>(null);
  let transactionName = $state("");
  let transactions = $state<string[]>([]);

  const setup = isTauri() ? crypto.randomUUID() : undefined;
  let preparedPath = $state("");

  onDestroy(() => {
    if (setup && preparedPath) void invoke("record_cancel", { setup }).catch(() => {});
  });

  async function openCertificateFolder() {
    busy = true;
    problem = "";
    try {
      if (recordingAt) {
        await invoke("record_open_certificate");
      } else {
        const settings = await loadRecorderSettings();
        preparedPath = await invoke<string>("record_prepare_certificate", { setup, ...settings });
      }
    } catch (error) { problem = String(error); }
    finally { busy = false; }
  }

  async function startRecording() {
    busy = true;
    problem = "";
    try {
      const { caDir, caDays } = await loadRecorderSettings();
      recordingAt = await api.recordStart(listenAddress, recordPort, recordInclude, recordExclude, caDir, caDays, preparedPath ? setup : undefined);
      preparedPath = "";
      transactions = [];

    } catch (error) {
      problem = String(error);
    }
    finally { busy = false; }
  }

  async function markTransaction() {
    const name = transactionName.trim() || `${String(transactions.length + 1).padStart(2, "0")}_Transaction`;
    await api.recordMark(name);
    transactions = [...transactions, name];
    transactionName = "";
  }

  async function stopRecording() {
    busy = true;
    try {
      const path = await api.recordStop();
      recordingAt = null;
      source = "har";
      busy = false;
      await load(path);
      if (analysis) step = 2;
    } catch (error) {
      problem = String(error);
      busy = false;
    }
  }

  async function close() {
    if (busy) return;
    if (recordingAt) await api.recordCancel();
    onClose();
  }
  let curlText = $state("");
  let curlOut = $state("");
  const curlCount = $derived(countCurl(curlText));
  const curlName = $derived(curlPlanName(curlText));

  async function finishCurl() {
    if (!looksLikeCurl(curlText)) {
      problem = "Paste a command that starts with curl.";
      return;
    }
    busy = true;
    problem = "";
    try {
      const addRequests = onCurl;
      if (addRequests) { await track("Adding curl requests", () => addRequests(curlText)); return; }
      const target = curlOut.trim();
      const result = await track("Importing curl requests", () => api.curlImport(curlText, target, curlName));
      onImported(result.path, [`Imported ${result.requests} request${result.requests === 1 ? "" : "s"} from curl`, ...result.notes]);
    } catch (error) {
      problem = String(error);
    }
    finally { busy = false; }
  }

  async function browseCurl() {
    const picked = await api.pickFolder();
    if (picked) curlOut = `${picked}/${MANIFEST}`;
  }

  const chosen = $derived(Object.entries(hosts).filter(([, on]) => on).map(([host]) => host));
  const rangeProblem = $derived(
    (delay === "random" || delay === "gaussian") && minMs > maxMs
      ? "The shortest pause cannot be longer than the longest."
      : thinkProblem(delay, thinkOn, thinkNames),
  );
  const fileName = $derived(harPath?.split(/[\\/]/).pop() ?? "");

  async function choose() {
    const picked = await api.pickHar();
    if (picked) await load(picked);
  }

  /** An import makes a project: a folder with this file, and the recordings beside it. */
  const MANIFEST = "breaktest.config.ts";
  /** The project file in the first of `folder`, `folder-2`, … that has none yet. */
  async function freeProject(folder: string): Promise<string> {
    for (let n = 1; n < 50; n++) {
      const file = `${n === 1 ? folder : `${folder}-${n}`}/${MANIFEST}`;
      try { await api.readFile(file); } catch { return file; }
    }
    return `${folder}/${MANIFEST}`;
  }

  async function load(picked: string) {
    harPath = picked;
    problem = "";
    busy = true;
    try {
      analysis = await track("Analyzing recording", () => api.harAnalyze(picked));
      sourceChoice = "";
      baseChoice = null;
      customBase = "";
      hosts = Object.fromEntries(analysis.hosts.map(([host]) => [host, true]));
      out = await freeProject(picked.replace(/\.har$/i, ""));
      flowId = analysis.source === "validation" ? httpFlowId(analysis.flowId, analysis.flowName, takenFlowIds(flows)) : flowIdFor(picked.split(/[\\/]/).pop() ?? "", takenFlowIds(flows));
      // A validation without think time recorded no pauses to take over.
      if (analysis.source === "validation") delay = analysis.recordedThinkTime === false ? "none" : "asRecorded";
    } catch (error) {
      analysis = null;
      problem = String(error);
    }
    busy = false;
  }

  $effect(() => {
    // A HAR of a browser validation has no file to choose and goes straight to the hosts, as a recording does.
    if (initial && !harPath) void load(initial).then(() => { if (analysis?.source === "validation") step = 2; });
  });

  // The user's and the project's own correlation rules count from the start.
  let rulesRead = false;
  $effect(() => {
    if (rulesRead) return;
    rulesRead = true;
    void api.ruleFiles(projectRoot).then((files) => (ruleFiles = [...new Set([...files, ...ruleFiles])])).catch(() => {});
  });

  async function browse() {
    const picked = await api.pickFolder();
    if (picked) out = `${picked}/${MANIFEST}`;
  }

  function setAll(on: boolean) {
    hosts = Object.fromEntries(Object.keys(hosts).map((host) => [host, on]));
  }

  async function finish(skipCorrelations = false) {
    const recording = harPath;
    if (!recording || !analysis) return;
    const options = baseOptions();
    if (skipCorrelations) {
      options.correlation = { noRules: true, generic: false, include: [], skip: [], ruleFiles: [] };
    }
    busy = true;
    problem = "";
    try {
      if (project) {
        if (beforeImport && !(await beforeImport())) return;
        const result = await track("Adding recorded flow", () => api.harImportProject(recording, project, flowId.trim(), options));
        onImported(result.path, [`Imported ${result.requests} requests in ${result.transactions} transactions`, ...result.notes]);
        return;
      }
      const result = await track("Creating project from recording", () => api.harImport(recording, out, options));
      onImported(result.path, [`Imported ${result.requests} requests in ${result.transactions} transactions`, ...result.notes]);
    } catch (error) {
      problem = String(error);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet filePicker(kind: Picker)}
  <div class="file">
    <button onclick={() => chooseSource(kind)} disabled={busy || ((kind === "k6" || kind === "playwright") && !k6Project)}>Choose {pickers[kind].label}…</button>
    {#if paths[kind]}<span class="mono">{paths[kind]}</span>{/if}
  </div>
{/snippet}

{#snippet certificateFolderLink()}
  <button class="certificate-link" onclick={openCertificateFolder} disabled={busy}>Open certificate folder</button>
{/snippet}

<div class="backdrop">
  <div class="wizard" class:proxy={source === "record" && step === 1} class:expanded={proxyExpanded} role="dialog" aria-modal="true" aria-labelledby="import-title" tabindex="-1">
    <header>
      <h3 id="import-title">{source === "curl" ? "Import curl" : source === "record" ? "Proxy Record" : fromValidation ? "Save as HTTP flow" : "Import"}</h3>
      {#if source === "har"}
      <ol>
        <li class:on={step === 1}>File</li>
        <li class:on={step === 2}>Hosts</li>
        <li class:on={step === 3}>Options</li>
        <li class:on={step === 4}>Correlations</li>
      </ol>
      {/if}
      {#if source === "record" && step === 1}
        <button class="ghost" onclick={() => proxyExpanded = !proxyExpanded}>{proxyExpanded ? "Restore width" : "Expand width"}</button>
      {/if}
      <button class="ghost" aria-label="Close import" title="Close import" onclick={close} disabled={busy}>×</button>
    </header>

    <div class="body" class:sources={step === 1 && !recordingAt}>
      {#if step === 1 && !recordingAt}
        <div class="source" role="tablist" aria-orientation="vertical">
          <button role="tab" disabled={busy} class:on={source === "har"} aria-selected={source === "har"} onclick={() => ((source = "har"), (problem = ""))}>HAR file</button>
          <button role="tab" class:on={source === "jmx"} aria-selected={source === "jmx"} onclick={() => ((source = "jmx"), (problem = ""))} disabled={busy || !!recordingAt}><img src={jmeterIcon} alt="" width="18" height="18" /> Import JMX</button>
          <button role="tab" class:on={source === "neoload"} aria-selected={source === "neoload"} onclick={() => ((source = "neoload"), (problem = ""))} disabled={busy || !!recordingAt}><img src={neoloadIcon} alt="" width="18" height="18" /> NeoLoad project</button>
          <button role="tab" class:on={source === "gatling"} aria-selected={source === "gatling"} onclick={() => ((source = "gatling"), (problem = ""))} disabled={busy || !!recordingAt}><img src={gatlingIcon} alt="" width="18" height="18" /> Gatling project</button>
          <button role="tab" class:on={source === "k6"} aria-selected={source === "k6"} onclick={() => ((source = "k6"), (problem = ""))} disabled={busy || !!recordingAt}><img src={k6Icon} alt="" width="18" height="18" /> k6 script</button>
          <button role="tab" class:on={source === "playwright"} aria-selected={source === "playwright"} onclick={() => ((source = "playwright"), (problem = ""))} disabled={busy || !!recordingAt}><img src={playwrightIcon} alt="" width="18" height="18" /> Playwright test</button>
          <button role="tab" class:on={source === "openapi"} aria-selected={source === "openapi"} onclick={() => ((source = "openapi"), (problem = ""))} disabled={busy || !!recordingAt}><img src={openapiIcon} alt="" width="18" height="18" /> OpenAPI</button>
          <button role="tab" class:on={source === "btz"} aria-selected={source === "btz"} onclick={() => ((source = "btz"), (problem = ""))} disabled={busy || !!recordingAt}>Packed project (.btz)</button>
          <button role="tab" class:on={source === "curl"} aria-selected={source === "curl"} onclick={() => ((source = "curl"), (problem = ""))} disabled={busy || !!recordingAt}>Paste curl</button>
          <button role="tab" disabled={busy} class:on={source === "record"} aria-selected={source === "record"} onclick={() => ((source = "record"), (problem = ""))}>Proxy Record</button>
        </div>
      {/if}
      {#if step === 1 && source === "record"}
        {#if !recordingAt}
          <p>Set your browser’s HTTP and HTTPS proxy to the recorder. To record HTTPS, trust the CA certificate for this recording.</p>
          {#if isTauri()}{@render certificateFolderLink()}{/if}
          {#if preparedPath}<p class="dim small mono">{preparedPath}</p>{/if}
          <div class="row listen-interface"><span>Listen on</span><Dropdown aria-label="Listen on" disabled={busy} bind:value={listenAddress} options={listenOptions} /></div>
          {#if interfaceError}<p class="dim small">Couldn’t list network interfaces. {interfaceError}</p>{/if}
          <label class="row"><span>Port</span><input type="number" min="1" max="65535" disabled={busy} bind:value={recordPort} /></label>
          <label class="row hostlist"><span>Record only these hosts</span><input class="mono" placeholder="all; or shop.example.com, .example.com" bind:value={recordInclude} /></label>
          <label class="row hostlist"><span>Never record (passed through)</span><input class="mono" placeholder="for example .google-analytics.com" bind:value={recordExclude} /></label>
        {:else}
          <RecorderRequests {api} address={recordingAt.address} />
          {#if listenAddress === "0.0.0.0"}<p class="dim small">On your phone, use this computer’s Wi-Fi or Ethernet IP address and port {recordPort} as the proxy.</p>{/if}
          <details class="certificate-help">
            <summary>Certificate setup</summary>
            {#if isTauri()}{@render certificateFolderLink()}{/if}
            <p class="dim small">For Firefox, import <span class="mono">{recordingAt.caPath}</span> under Certificates → View Certificates → Authorities and enable trust for websites. For system trust, open the certificate and approve it in your certificate settings.</p>
            <p class="dim small">A client using this proxy can also download the certificate at <code>http://bt.recorder/ca.cer</code>. On mobile, transfer the .cer file and install it as a CA in device settings. On iOS, enable full trust under Certificate Trust Settings.</p>
          </details>
          <div class="file">
            <input class="mono" placeholder="Transaction name, for example Log in" bind:value={transactionName} onkeydown={(e) => e.key === "Enter" && markTransaction()} />
            <button onclick={markTransaction}>Start transaction</button>
          </div>
          {#if transactions.length}<p class="dim small">Transactions: {transactions.join(" → ")}</p>{:else}<p class="dim small">Without transactions, a new one starts after an idle gap.</p>{/if}
        {/if}
      {:else if step === 1 && source === "k6"}
        <p>{k6Project ? "Add the flows and tests from a k6 script to this project." : "Open a project to import a k6 script."}</p>
        {@render filePicker("k6")}
        <label class="dim small" for="k6-paste">Or paste a k6 script</label>
        <textarea id="k6-paste" class="mono curl" rows="10" spellcheck="false" disabled={busy || !k6Project}
          placeholder={"import http from 'k6/http';\n\nexport default function () {\n  http.get('https://example.com/');\n}"}
          oninput={(e) => { if (e.currentTarget.value.trim()) paths.k6 = undefined; }} bind:value={k6Text}></textarea>
      {:else if step === 1 && source === "playwright"}
        <p>{k6Project ? "Add the tests of a Playwright spec to this project as browser flows, with a test that runs each once." : "Open a project to import a Playwright test."}</p>
        {@render filePicker("playwright")}
        <label class="dim small" for="playwright-paste">Or paste a Playwright test</label>
        <textarea class="mono curl" rows="10" spellcheck="false" disabled={busy || !k6Project} placeholder={"import { test, expect } from '@playwright/test';\n\ntest('checkout', async ({ page }) => {\n  await page.goto('https://shop.example.com/');\n  await expect(page.getByText('Welcome')).toBeVisible();\n});"} id="playwright-paste" oninput={(e) => { if (e.currentTarget.value.trim()) paths.playwright = undefined; }} bind:value={playwrightText}></textarea>
        <p class="dim small">Steps become transactions; <span class="mono">expect</span> stays as written (bt has Playwright's). What cannot be converted is marked <span class="mono">TODO(bt import)</span> in the flow. For a whole Playwright folder with its configuration and page objects, use <span class="mono">bt import-playwright</span>.</p>
      {:else if step === 1 && source === "jmx"}
        <p>{project ? "Add the JMeter plan to the open project." : "Convert a JMeter plan into a BreakTest project."}</p>
        {@render filePicker("jmx")}
      {:else if step === 1 && source === "gatling"}
        <p>Choose a Gatling project folder to {project ? "add flows to this project" : "create a BreakTest project beside it"}. Studio reads Scala, Java and Kotlin sources without running them.</p>
        <p>Scenarios become flows and setups become tests. Review the report for custom actions and workload settings.</p>
        {@render filePicker("gatling")}
      {:else if step === 1 && source === "neoload"}
        <p>{project ? "Add the User Paths of a NeoLoad project, as a .zip export or its .nlp file, to the open project as flows." : "Convert the User Paths of a NeoLoad project, as a .zip export or its .nlp file, into flows of a BreakTest project beside it."}</p>
        {@render filePicker("neoload")}
      {:else if step === 1 && source === "openapi"}
        <p>{project ? "Add request functions to this project" : "Create a project with request functions"} from OpenAPI 3 or Swagger 2 JSON. Studio creates one module per tag.</p>
        {@render filePicker("openapi")}
        <label class="dim small" for="openapi-url">Or enter a document URL</label>
        <input id="openapi-url" class="mono" type="url" spellcheck="false" placeholder="https://api.example.com/openapi.json"
          oninput={(e) => { if (e.currentTarget.value.trim()) paths.openapi = undefined; }} bind:value={openapiUrl}
          disabled={busy || !!openapiText.trim()} onkeydown={(e) => e.key === "Enter" && openapiAddress && importOpenApi()} />
        <label class="dim small" for="openapi-paste">Or paste JSON</label>
        <textarea id="openapi-paste" class="mono curl" rows="8" spellcheck="false" disabled={busy || !!openapiUrl.trim()}
          placeholder={'{\n  "openapi": "3.0.3",\n  "info": { "title": "Shop", "version": "1" },\n  "paths": {\n    "/pets": { "get": { "operationId": "listPets" } }\n  }\n}'}
          oninput={(e) => { if (e.currentTarget.value.trim()) paths.openapi = undefined; }} bind:value={openapiText}></textarea>
        <p class="dim small">Studio reads the document without calling its API operations.</p>
      {:else if step === 1 && source === "btz"}
        <p>{project ? "Add a packed project (.btz, from Export pack or bt pack) to this project: its flow modules go into a folder of their own under flows/, its data files keep their paths, and its tests and profiles are added to breaktest.config.ts." : "Open a packed project (.btz, from Export pack or bt pack): it is unpacked into a project folder of its own and opened."}</p>
        {#if project}<p class="dim small">A test or profile whose name the project already has is added under another name. A data file the project already has with other contents stops the import; nothing is changed then.</p>{/if}
        {@render filePicker("btz")}
      {:else if step === 1 && source === "curl"}
        <p>Paste one or more curl commands, for example from the browser's network tab (Copy → Copy as cURL, or Copy all as cURL).</p>
        <textarea class="mono curl" rows="10" spellcheck="false" placeholder={"curl 'https://shop.example.com/api/cart' \\\n  -H 'accept: application/json' \\\n  --data-raw '{\"item\":7}'"} bind:value={curlText}></textarea>
        {#if curlText.trim()}
          {#if curlCount}<p class="ok small">{curlCount} curl command{curlCount === 1 ? "" : "s"}</p>{:else}<p class="bad small">No curl command found.</p>{/if}
        {/if}
        <p class="dim small">{onCurl ? "Headers, cookies, body, timeouts and redirects are imported with the request. Authentication, proxy, DNS and client certificates can be set in the profile." : "The new project includes request and connection settings from curl."} Files named with <span class="mono">@file</span> are read from the project folder.</p>
        {#if !onCurl}<label class="row out">
          <span>New project</span>
          <input class="mono" bind:value={curlOut} placeholder="Choose a folder for the project" />
          <button onclick={browseCurl}>Folder…</button>
        </label>{/if}
      {:else if step === 1}
        <p>Choose a HAR from the BreakTest HAR Recorder or export one from your browser’s Network tab.</p>
        <div class="file">
          <button onclick={choose} disabled={busy}>Choose HAR file…</button>
          <span class="mono dim">{harPath ?? "No file selected"}</span>
        </div>
        {#if busy}<p class="dim">Reading HAR…</p>{/if}
        {#if analysis}<p class="ok">{analysis.requests} requests across {analysis.hosts.length} hosts</p>{/if}
        <aside>
          <b>BreakTest HAR Recorder</b>
          <p class="dim">Mark each action as you record, such as “Sign in” or “Checkout”. Studio imports each <strong>named transaction</strong> with its requests already grouped.</p>
          <div class="store-links">
            {#each browsers as browser (browser.key)}
              <a href={stores[browser.key]} target="_blank" rel="noopener noreferrer" onclick={(event) => openStore(event, browser.key)}><img src={browser.icon} width="20" height="20" alt="" />{browser.name}</a>
            {/each}
          </div>
        </aside>
      {:else if step === 2 && analysis}
        {#if fromValidation}<p>From a browser validation of flow “{analysis.flowName ?? analysis.flowId}”: the requests its browser sent.</p>{/if}
        <p>Select the hostnames to include:</p>
        <div class="bulk">
          <button onclick={() => setAll(true)}>Select All</button>
          <button onclick={() => setAll(false)}>Unselect All</button>
          <span class="dim">{chosen.length} of {analysis.hosts.length} selected</span>
        </div>
        <ul class="hosts">
          {#each hostGroups as group (group.domain)}
            {@const state = groupSelection(group, hosts)}
            <li>
              {#if group.hosts.length > 1}
                <div class="host-group">
                  <button class="ghost expand" aria-label={`${expanded[group.domain] ? 'Collapse' : 'Expand'} ${group.domain}`} aria-expanded={!!expanded[group.domain]} onclick={()=>expanded[group.domain]=!expanded[group.domain]}>{expanded[group.domain] ? '▾' : '▸'}</button>
                  <label><input type="checkbox" checked={state.checked} indeterminate={state.indeterminate} onchange={e=>{for(const [host] of group.hosts)hosts[host]=e.currentTarget.checked;}} /> <span class="mono">*.{group.domain}</span> <span class="dim">({group.hosts.length} hosts · {group.requests} requests)</span></label>
                </div>
                {#if expanded[group.domain]}
                  <ul class="subhosts">{#each group.hosts as [host, count] (host)}<li><label><input type="checkbox" bind:checked={hosts[host]} /> <span class="mono">{host}</span> <span class="dim">({count} requests)</span></label></li>{/each}</ul>
                {/if}
              {:else}
                {@const [host, count] = group.hosts[0]}
                <label class="single-host"><input type="checkbox" bind:checked={hosts[host]} /> <span class="mono">{host}</span> <span class="dim">({count} requests)</span></label>
              {/if}
            </li>
          {/each}
        </ul>
      {:else if step === 3 && analysis}
        {#if inputSummary}<p class="dim small">{inputSummary}</p>{/if}
        {#if origins.length}
          <div class="base-origin" class:custom={baseSelection === "custom"}>
            <label for="import-base-url">Base URL</label>
            <Dropdown id="import-base-url" aria-label="Base URL" value={baseSelection} onchange={selectBase}
              options={[...origins.map(([host, origin]) => ({value:origin, label:origin, disabled:!hosts[host]})),
                {value:"custom", label:"Custom URL…"}, {value:"", label:"Unset (use recorded URLs)"}]} />
            {#if baseSelection === "custom"}
              <input type="url" aria-label="Custom base URL" aria-invalid={!!baseProblem} spellcheck="false" bind:value={customBase} />
            {/if}
          </div>
          {#if baseProblem}<p class="bad small" role="alert">{baseProblem}</p>{/if}
        {/if}
        <label class="check"><input type="checkbox" bind:checked={ignoreErrors} /> Ignore requests with recorded 4xx or 5xx responses</label>
        <label class="check"><input type="checkbox" bind:checked={addIndex} /> Add index number -### to requests</label>
        <label class="row"><span>Preflight requests</span>
          <Dropdown aria-label="Preflight requests" value={separatePreflights ? "separate" : "attach"}
            onchange={value => separatePreflights = value === "separate"}
            options={[{value:"attach", label:"Attach to originating request"}, {value:"separate", label:"Keep as separate OPTIONS requests"}]} />
        </label>
        <label class="check" title="Keep request headers beginning with Sec-, such as Sec-Fetch-Mode and Sec-CH-UA. Sec-WebSocket-* handshake headers are always kept."><input type="checkbox" bind:checked={includeSecHeaders} /> Include Sec-* headers</label>
        <label class="check" title="Each request gets a readable `id` (for example `api-csrf`) that names the recorded request and response it was made from"><input type="checkbox" bind:checked={recordIds} /> Give each request an id (links it to its recording)</label>
        {#if !analysis.explicitTransactions}<label class="row">
          <span>New transaction after idle (seconds)</span>
          <input type="number" min="1" bind:value={idleSeconds} />
        </label>
        {:else}<p class="dim small">This recording carries the recorder's own transactions; those are used.</p>{/if}

        <fieldset>
          <legend>Transaction delay</legend>
          <div class="modes">
            {#each [["asRecorded", "As Recorded"], ["fixed", "Fixed"], ["random", "Random"], ["gaussian", "Gaussian"], ["none", "None"]] as [value, label] (value)}
              <label><input type="radio" name="delay" {value} bind:group={delay} disabled={value === "asRecorded" && noRecordedPauses} /> {label}</label>
            {/each}
          </div>
          {#if noRecordedPauses}<p class="dim small">The validation ran without think time, so there are no recorded pauses.</p>{/if}
          {#if thinkOffered(delay)}
            <label class="check"><input type="checkbox" bind:checked={thinkOn} /> Use variables for think time</label>
          {/if}
          {#if delay === "asRecorded"}
            <label class="row"><span>Random +/- (%)</span><input type="number" min="0" max="100" bind:value={percent} /></label>
          {:else if delay === "fixed"}
            <div class="row" class:with-variable={thinkOn}>
              <label for="think-fixed-ms">Fixed delay (ms)</label>
              {#if thinkOn}<input type="text" bind:value={thinkNames.fixed} spellcheck="false" aria-label="Variable for the delay" />{/if}
              <input id="think-fixed-ms" type="number" min="0" bind:value={fixedMs} />
            </div>
          {:else if delay === "random" || delay === "gaussian"}
            <div class="row" class:with-variable={thinkOn}>
              <label for="think-min-ms">Minimum delay (ms)</label>
              {#if thinkOn}<input type="text" bind:value={thinkNames.min} spellcheck="false" aria-label="Variable for the minimum delay" />{/if}
              <input id="think-min-ms" type="number" min="0" bind:value={minMs} />
            </div>
            <div class="row" class:with-variable={thinkOn}>
              <label for="think-max-ms">Maximum delay (ms)</label>
              {#if thinkOn}<input type="text" bind:value={thinkNames.max} spellcheck="false" aria-label="Variable for the maximum delay" />{/if}
              <input id="think-max-ms" type="number" min="0" bind:value={maxMs} />
            </div>
          {/if}
          {#if thinkOffered(delay) && thinkOn}
            <p class="dim small">Edit these variables in the project profile to change think time across the script.</p>
          {/if}
          {#if rangeProblem}<p class="bad small">{rangeProblem}</p>{/if}
        </fieldset>

        {#if analysis.uploads.length}
          <fieldset>
            <legend>File upload detected</legend>
            <p class="dim small">Uploaded file(s): {analysis.uploads.join(", ")}</p>
            <label class="check"><input type="radio" name="uploads" value="saveFiles" bind:group={uploads} /> Save the files in the project (recommended)</label>
            <label class="check"><input type="radio" name="uploads" value="referenceOnly" bind:group={uploads} /> Do not save files; reference the file names (provide files yourself)</label>
            <label class="check"><input type="radio" name="uploads" value="recordedBody" bind:group={uploads} /> Keep the recorded upload content as the request body</label>
          </fieldset>
        {/if}

      {:else if step === 4 && analysis}
        <p>Values the server hands out that later requests send back. A checked one is taken from the response when the plan runs, instead of being sent as recorded.</p>
        {#if proposing}
          <ImportProgress update={["Checking correlation rules against the selected requests", 0, 0]} />
        {:else if !proposals.length && !problem}
          <p class="dim">No correlations found. The recording may hold no response bodies, or nothing it receives is sent back.</p>
        {:else}
          <div class="correlations">
            {#each proposalGroups as group (group.title)}
              {@const state = groupState(chosenCorrelations, group)}
              <h4>
                <input type="checkbox" aria-label={`All of ${group.title}`} checked={state === "all"} indeterminate={state === "some"} onchange={(e) => (chosenCorrelations = setGroup(chosenCorrelations, group, e.currentTarget.checked))} />
                {group.title} <span class="dim">({group.items.length})</span>{#if group.generic}<span class="dim small"> · off unless checked; review before use</span>{/if}
                <span class="group-bulk"><button class="ghost" onclick={() => (chosenCorrelations = setGroup(chosenCorrelations, group, true))}>All</button><button class="ghost" onclick={() => (chosenCorrelations = setGroup(chosenCorrelations, group, false))}>None</button></span>
              </h4>
              <ul>
                {#each group.items as proposal (proposal.id)}
                  <li>
                    <label>
                      <input type="checkbox" bind:checked={chosenCorrelations[proposal.id]} disabled={alwaysApplied(proposal)} />
                      <span><b>{proposal.name}</b> → <span class="mono">${"{"}{proposal.variable}{"}"}</span></span>
                    </label>
                    <div class="detail dim small">
                      {#if alwaysApplied(proposal)}<span>Secrets are always read with vu.secret()</span>{:else}<span class="mono value" title={proposal.value}>{proposal.value}</span>{/if}
                      <span>from <span class="mono">{proposal.sourceLabel}</span>, sent by {proposal.targets.length} later request{proposal.targets.length === 1 ? "" : "s"}{#if proposal.targetLabels.length}&nbsp;(<span class="mono">{proposal.targetLabels.slice(0, 2).join(", ")}{proposal.targetLabels.length > 2 ? ", …" : ""}</span>){/if}</span>
                    </div>
                  </li>
                {/each}
              </ul>
            {/each}
          </div>
        {/if}
        <div class="bulk">
          <button onclick={addRules} disabled={proposing || busy}>Add rules file…</button>
          {#each ruleFiles as file (file)}<span class="mono dim small">{file.split(/[\\/]/).pop()}</span>{/each}
        </div>
      {/if}
      {#if step >= 3 && analysis}
        {#if project}
          <p class="dim small">The recording is added to the open project as a new flow.</p>
          <label class="row out"><span>Flow id</span><input class="mono" bind:value={flowId} placeholder="recorded" /><span class="dim small">{projectFlowFile(flowId.trim())}</span></label>
        {:else}
          <label class="row out">
            <span>New project</span>
            <input class="mono" bind:value={out} />
            <button onclick={browse}>Folder…</button>
          </label>
        {/if}
      {/if}
      {#if problem}<p class="bad">{problem}</p>{/if}
    </div>

    {#if progress}<div class="import-status"><ImportProgress update={progress} /></div>{/if}
    <footer>
      <button class="ghost" onclick={close} disabled={busy}>{newProject && source !== "k6" && source !== "playwright" && step === 1 && !recordingAt ? "Start with a plain project" : "Cancel"}</button>
      <span class="spacer"></span>
      {#if step > 1}<button onclick={() => (step -= 1)} disabled={busy || proposing || (fromValidation && step === 2)}>Back</button>{/if}
      {#if source === "record"}
        {#if recordingAt}
          <button class="primary" onclick={stopRecording} disabled={busy}>{busy ? "Stopping…" : "Stop and import"}</button>
        {:else}
          <button class="primary" onclick={startRecording} disabled={busy}>Start recording</button>
        {/if}
      {:else if source === "k6"}
        <button class="primary" onclick={importK6} disabled={busy || !k6Project || (!paths.k6 && !k6Text.trim())}>{busy ? "Importing…" : "Import into project"}</button>
      {:else if source === "playwright"}
        <button class="primary" onclick={importPlaywright} disabled={busy || !k6Project || (!paths.playwright && !playwrightText.trim())}>{busy ? "Importing…" : "Import into project"}</button>
      {:else if source === "jmx" || source === "neoload" || source === "gatling"}
        {@const kind = source}
        <button class="primary" onclick={() => continueProject(kind)} disabled={busy || !paths[kind]}>{kind === "neoload" ? "Continue" : project ? "Import into project" : "Create project"}</button>
      {:else if source === "btz"}
        <button class="primary" onclick={importPack} disabled={busy || !paths.btz}>{busy ? "Importing…" : project ? "Import into project" : "Open project"}</button>
      {:else if source === "openapi"}
        <button class="primary" onclick={importOpenApi} disabled={busy || !openapiSource}>{busy ? "Importing…" : openapiAddress ? "Import from URL" : project ? "Import into project" : "Create project"}</button>
      {:else if source === "curl"}
        <button class="primary" onclick={finishCurl} disabled={busy || !curlCount || (!onCurl && !curlOut.trim())}>{busy ? "Importing…" : onCurl ? "Add requests" : "Create project"}</button>
      {:else if step < 3}
        <button class="primary" onclick={next} disabled={!analysis || busy || (step === 2 && chosen.length === 0)}>Next</button>
      {:else}
        {#if step === 3}
          <button class:primary={inputs.length > 0} onclick={next} disabled={!analysis || busy || !!baseProblem || !!rangeProblem}>Check correlation rules</button>
        {/if}
        <button class:primary={step !== 3 || inputs.length === 0} onclick={() => finish(step === 3)} disabled={busy || proposing || !!baseProblem || !!rangeProblem || (project ? !flowId.trim() : !out.trim())}>{busy ? "Importing HAR…" : step === 3 ? "Import without correlations" : "Finish import"}</button>
      {/if}
    </footer>
  </div>
</div>

<style>
  .import-status { flex: none; padding: 0 18px; border-top: 1px solid var(--line); }
  .certificate-help { margin-top: 10px; }
  .certificate-help summary { cursor: pointer; }
  .certificate-link { padding: 0; border: 0; background: transparent; color: var(--accent); text-decoration: underline; cursor: pointer; }
  .store-links { display: flex; flex-wrap: wrap; gap: 6px 16px; }
  .store-links a { display: inline-flex; align-items: center; gap: 8px; padding: 7px 12px; border: 1px solid var(--line); border-radius: 6px; color: inherit; text-decoration: none; background: var(--panel); }
  .store-links a:hover { border-color: var(--accent); }
  aside .store-links { margin-top: 12px; }
  .source img { flex: none; }
  .base-origin { display: grid; grid-template-columns: max-content minmax(0, 1fr); align-items: center; gap: 8px 12px; margin-bottom: 14px; }
  .base-origin.custom { grid-template-columns: max-content minmax(0, 1fr) minmax(0, 2fr); }
  .backdrop {
    position: fixed;
    inset: 0;
    background: rgb(0 0 0 / 0.4);
    display: grid;
    place-items: center;
    z-index: 10;
  }

  .wizard {
    width: min(780px, 94vw);
    max-height: 86vh;
    display: flex;
    flex-direction: column;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 12px;
    box-shadow: 0 18px 50px rgb(0 0 0 / 0.4);
  }

  .wizard.proxy {
    max-height: 94vh;
  }

  .wizard.proxy.expanded {
    width: 96vw;
  }

  header {
    display: flex;
    align-items: center;
    padding: 14px 18px 10px;
    border-bottom: 1px solid var(--line);
  }

  h3 {
    margin: 0;
    flex: 1;
  }

  ol {
    display: flex;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    counter-reset: step;
  }

  ol li {
    counter-increment: step;
    color: var(--dim);
    padding: 2px 10px;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 12px;
  }

  ol li::before {
    content: counter(step) ". ";
  }

  ol li.on {
    color: var(--text);
    background: var(--select);
    font-weight: 600;
  }

  .body {
    padding: 14px 18px;
    overflow: auto;
    min-height: 280px;
    user-select: text;
  }

  .file,
  .bulk {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 10px 0;
  }

  .body.sources {
    display: grid;
    grid-template-columns: 170px minmax(0, 1fr);
    column-gap: 18px;
    align-content: start;
  }

  .body.sources > * {
    grid-column: 2;
  }

  .file button { flex: none; }
  .file span { min-width: 0; overflow-wrap: anywhere; }
  #openapi-url { min-width: 0; margin: 6px 0 12px; }
  label + textarea.curl { margin-top: 6px; }

  .body.sources > .source + p {
    margin-top: 0;
  }

  .source {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .body.sources > .source {
    grid-column: 1;
    grid-row: 1 / span 40;
    align-self: start;
    position: sticky;
    top: 0;
  }

  .source button {
    display: flex;
    align-items: center;
    gap: 8px;
    text-align: left;
  }

  .source button:not(:has(img))::before {
    content: "";
    flex: none;
    width: 18px;
    height: 18px;
  }

  .row.hostlist {
    grid-template-columns: 220px 1fr;
  }

  .source button.on {
    background: var(--select);
    font-weight: 600;
  }

  textarea.curl {
    width: 100%;
    box-sizing: border-box;
    resize: vertical;
    font-size: 12px;
  }

  aside {
    margin-top: 22px;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 10px 12px;
    background: var(--bg);
  }

  aside p {
    margin: 4px 0 0;
  }

  .host-group { display: flex; align-items: center; gap: 3px; }
  .expand { width: 22px; padding: 0; flex: none; }
  .subhosts { list-style: none; padding-left: 25px; }
  .single-host { padding-left: 25px; }
  .hosts label { overflow-wrap: anywhere; }
  .hosts {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 40vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
  }

  .hosts li {
    padding: 4px 10px;
    border-bottom: 1px solid var(--line);
  }

  .hosts li:last-child {
    border-bottom: none;
  }


  .correlations {
    max-height: 42vh;
    overflow: auto;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 0 10px;
  }

  .correlations h4 {
    margin: 10px 0 4px;
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .group-bulk {
    margin-left: auto;
    display: flex;
    gap: 2px;
    font-weight: normal;
  }

  .group-bulk button {
    font-size: 11px;
    padding: 1px 6px;
  }

  .correlations ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .correlations li {
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
  }

  .correlations li:last-child {
    border-bottom: none;
  }

  .detail {
    display: flex;
    flex-direction: column;
    padding-left: 24px;
    overflow-wrap: anywhere;
  }

  .value {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .check {
    display: block;
    margin: 6px 0;
  }

  .row {
    display: grid;
    grid-template-columns: 260px 140px;
    align-items: center;
    gap: 10px;
    margin: 8px 0;
  }

  .row.listen-interface {
    grid-template-columns: minmax(max-content, 260px) minmax(0, 1fr);
  }

  .row.with-variable {
    grid-template-columns: minmax(0, 260px) minmax(0, 140px) minmax(0, 140px);
  }

  .row.with-variable input { min-width: 0; }

  .row.out {
    grid-template-columns: 110px 1fr auto;
    margin-top: 14px;
  }

  fieldset {
    border: 1px solid var(--line);
    border-radius: 8px;
    margin: 12px 0;
    padding: 8px 12px 10px;
  }

  legend {
    color: var(--dim);
    padding: 0 6px;
  }

  .modes {
    display: flex;
    gap: 16px;
    margin-bottom: 4px;
  }

  .small {
    font-size: 12px;
    margin: 4px 0;
  }

  footer {
    display: flex;
    gap: 8px;
    padding: 10px 18px 14px;
    border-top: 1px solid var(--line);
  }

  .spacer {
    flex: 1;
  }

  .ok {
    color: var(--ok);
  }

  .bad {
    white-space: pre-wrap;
    color: var(--bad);
  }
</style>
