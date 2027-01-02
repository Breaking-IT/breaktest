<script lang="ts">
  import { askShortcut } from "./element-agent";
  import { isMatchKind, matchKindFor, matchLabels, streamLabels } from "./stream-steps";
  // The plan as a tree, in sections: tests, profiles, shared (header sets and transactions),
  // flows, files. The tree takes the keyboard: the arrow keys move a cursor over the visible
  // rows (outline-nav.ts), Delete removes the element under it.
  import { onDestroy, tick, untrack } from "svelte";
  import { uidsOf } from "./outline-edit";
  import { SECTIONS, visibleRows, keyAction, rowAfterRemove, sectionRowId, shownChildren, undoKey, followSelection, afterDrag, type Cursor } from "./outline-nav";
  import { nodeKey, type OutlineNode } from "./backend";
  import type { Entity } from "./project-entities";
  import type { FlagMark } from "./plan-flags";
  import { accepts, movable, canInsert, tsContainer, canRemove, canDuplicate, lookOf, type Placement } from "./outline-rules";
  import { FOLDER_ROW, FOLDER_SECTIONS, foldable, folderKey, folderOf, folderTree, itemsIn, type EmptyFolder, type FolderSection } from "./folders";
  import { outlineView, hasSteps, CODE_ROW, type OutlineMode } from "./outline-view";


  let { emptyFolders = [], onNewFolder, onRenameFolder, onRemoveFolder, onMoveToFolder, onAsk, onToggle, manifestFile, onValidate, onFolder, onNewFile, onRename, onOpenResult, onEntity, nodes, selected, onSelect, onMove, onAdd, onAddFunction, onCsv, flags = {}, onToggleFlag, onRemoveMany, onRemove, onDefaultProfile, onDuplicate, onExtract, scriptActions, onUndo, current = true, remembered = [] }: { onToggle?:(node:OutlineNode)=>void; onAsk?:(node:OutlineNode,x:number,y:number)=>void; manifestFile:string; onValidate?:(flow:string)=>void; onFolder?:(folder:string)=>void; /** New file in a folder of the project (relative to it, empty for its top). */ onNewFile?:(folder:string)=>void; /** Rename a file or folder of the Files section. */ onRename?:(node:OutlineNode)=>void; /** Folders made in Studio with nothing in them yet. */ emptyFolders?:EmptyFolder[]; /** A new folder in a section, inside `parent` when given. */ onNewFolder?:(section:FolderSection,parent:string)=>void; onRenameFolder?:(folder:OutlineNode)=>void; onRemoveFolder?:(folder:OutlineNode)=>void|Promise<void>; /** Puts items in a folder (empty for none), or asks which one. */ onMoveToFolder?:(items:OutlineNode[],folder?:string)=>void|Promise<void>; onOpenResult?:(n:OutlineNode)=>void; onAddFunction?:(target:OutlineNode,fn:OutlineNode)=>void; onEntity:(section:Entity,folder?:string)=>void; remembered?: OutlineNode[]; /** Actions on a step an imported script's marker is about: translate it with an agent. */ scriptActions?: (node: OutlineNode) => { label: string; run: () => void }[]; onDuplicate?: (node: OutlineNode) => void; onExtract?: (node: OutlineNode) => void; onUndo?: (redo: boolean) => void | Promise<void>; nodes: OutlineNode[]; selected: string; onSelect: (node: OutlineNode) => void | Promise<void>; onMove: (source: OutlineNode, target: OutlineNode, placement: Placement) => void | Promise<void>; onAdd: (target: OutlineNode | null, kind: string, placement: Placement) => void; onCsv: (node: OutlineNode) => void; flags?: Record<string, FlagMark>; onToggleFlag: (node: OutlineNode) => void; onRemoveMany:(nodes:OutlineNode[])=>Promise<unknown>; onRemove: (node: OutlineNode) => void | Promise<void>; onDefaultProfile: (node: OutlineNode) => void; current?: boolean } = $props();
  // The steps view puts the samplers forward and keeps code quiet; the code view shows every
  // statement (outline-view.ts). The choice is kept for the next start.
  let mode = $state<OutlineMode>(readMode());
  function readMode(): OutlineMode { try { return localStorage.getItem("bt-outline-view") === "code" ? "code" : "steps"; } catch { return "steps"; } }
  function toggleMode() {
    mode = mode === "steps" ? "code" : "steps";
    try { localStorage.setItem("bt-outline-view", mode); } catch { /* not kept */ }
  }
  const displayed = $derived(outlineView(nodes, mode));
  /** The icon a row shows: in the steps view a call that holds steps is no code. */
  const lookFor = (node: OutlineNode) => { const look = lookOf(node); return look === "code" && node.kind === "call" && mode === "steps" && hasSteps(node) ? "script" : look; };
  const fallback: Record<string, string> = { test: "tests", flow: "flows", fragment: "shared", headerProfile: "shared", profile: "profiles" };
  const sectionOf = (node: OutlineNode) => node.section ?? fallback[node.kind] ?? "files";
  /** Shared is organised in two groups: the reusable header sets and the shared transactions. */
  const group = (id: string, label: string, kind: string): OutlineNode => ({ kind: "sharedGroup", label, detail: id, path: ["@shared", id], section: "shared", line: 0, children: displayed.filter(node => node.kind === kind) });
  // Every section shows with a heading, Tests, Profiles, Flows and Shared even when empty.
  const sections = $derived(SECTIONS.map(section => {
    const items = section.id === "shared" ? [group("headers", "Headers", "headerProfile"), group("transactions", "Functions", "fragment")] : displayed.filter(node => sectionOf(node) === section.id && (section.id !== "files" || ["file","folder"].includes(node.kind)));
    return { ...section, nodes: FOLDER_SECTIONS.includes(section.id) ? folderTree(items, section.id as FolderSection, displayed, emptyFolders) : items, count: section.id === "shared" ? items.reduce((n, g) => n + g.children.length, 0) : items.length };
  }).filter(section => section.count || section.nodes.length || (nodes.length && section.id !== "files")));
  const samplerProtocols = [
    { title: "WebSocket", items: (["wsConnect", "wsSend", "wsReceive", "wsClose"] as const).map(kind => [kind, streamLabels[kind]]) },
    { title: "SSE", items: (["sseConnect", "sseReceive", "sseClose"] as const).map(kind => [kind, streamLabels[kind]]) },
    { title: "UDP", items: [["udpSend", "UDP Send"], ["udpReceive", "UDP Receive"]] },
  ];
  const stepGroups = [
    { title: "Browser errors", items: [["allowBrowserError", "Allow browser errors"], ["removeBrowserAllowance", "Remove browser allowance"]] },
    { title: "Controllers", items: [["transaction", "Transaction"], ["repeat", "Loop"], ["while", "While loop"], ["forEach", "For each"], ["if", "If condition"], ["chance", "Random condition"], ["parallel", "Parallel"], ["retry", "Retry"], ["background", "Background task"], ["try", "Try / catch"]] },
    { title: "Actions", items: [["think", "Sleep"], ["set", "Set variable"], ["log", "Log message"], ["stop", "Stop iteration"]] },
  ];
  let menu = $state<{x: number; y: number; node: OutlineNode | null} | null>(null);
  let menuElement = $state<HTMLDivElement>();
  let menuSection=$state<Entity|null>(null);
  let menuFolder=$state<OutlineNode|null>(null);
  let folderTarget=$state<string|null>(null);
  function context(event: MouseEvent, node: OutlineNode | null, section:Entity|null=null) {
    event.preventDefault(); event.stopPropagation(); cancel();
    if (node?.kind === "customCode") return;
    if (!node || !marked.includes(key(node))) marked=[];
    if (node?.kind === FOLDER_ROW) pointAt(key(node));
    else if (node && node.kind !== "sharedGroup" && !marked.length) onSelect(node);
    folderTarget=(event.target as Element).closest<HTMLElement>("[data-project-folder]")?.dataset.projectFolder ?? null;
    menuFolder=node?.kind===FOLDER_ROW?node:null;
    menuSection=section ?? (menuFolder?.section as Entity | undefined) ?? (node?.kind==="sharedGroup"?node.detail as Entity:null);
    functionsOpen = false;
    menu = {x: Math.max(0, Math.min(event.clientX, window.innerWidth - 250)), y: 4, node};
    void tick().then(() => {
      if (!menu || !menuElement) return;
      menu.y = Math.max(4, Math.min(event.clientY, window.innerHeight - menuElement.offsetHeight - 4));
      menuElement.querySelector<HTMLButtonElement>("button")?.focus({ preventScroll: true });
    });
  }
  const diskEntry = (node: OutlineNode | null | undefined) => node?.path[0] === "@file";
  /** A file or folder of the Files section, other than the project's configuration. */
  const renamable = (node: OutlineNode | null) => diskEntry(node) && !!node!.file && node!.file !== manifestFile;
  const removable = (node: OutlineNode | null) => !!node && (diskEntry(node) ? !!node.file && node.file !== manifestFile : node.kind !== "customCode" && (["test","profile","flow","headerProfile"].includes(node.kind) || canRemove(node) || (!!node.file && (node.kind === "file" || !node.path.length))));
  function add(kind: string) {
    if (menu) {
      if (menu.node && (isMatchKind(kind) || tsContainer(menu.node))) expanded[openKey(menu.node)] = true;
      onAdd(menu.node, kind, "inside");
    }
    menu = null;
  }
  // The project's functions, for calling one from a flow: all of them, or with more than a
  // few the ones whose name or file holds what is typed.
  let functionFilter = $state("");
  // While the functions are listed the menu is wider: their names are long.
  let functionsOpen = $state(false);
  const functions = $derived(displayed.filter(node => node.kind === "fragment"));
  const offered = $derived.by(() => {
    const wanted = functionFilter.trim().toLowerCase();
    return wanted ? functions.filter(fn => `${fn.label} ${fn.file ?? ""}`.toLowerCase().includes(wanted)) : functions;
  });
  /** Whether `node` is the function `fn` itself or a step of it: a function does not call itself. */
  const within = (node: OutlineNode, fn: OutlineNode) => (node.file ?? "") === (fn.file ?? "") && fn.path.every((part, i) => node.path[i] === part);
  function addFunction(fn: OutlineNode) {
    if (menu?.node && onAddFunction) {
      if (tsContainer(menu.node)) expanded[openKey(menu.node)] = true;
      onAddFunction(menu.node, fn);
    }
    menu = null;
  }
  let dragging = $state<OutlineNode | null>(null);
  let drop = $state<{ key: string; placement: Placement } | null>(null);
  /** Where a dragged test, profile or flow would go: a folder, or empty for none. */
  let folderDrop = $state<string | null>(null);
  let pending: { node: OutlineNode; x: number; y: number; id: number } | null = null;
  let movedPointer = false;
  let pointer = $state({ x: 0, y: 0 });
  const flattened = $derived.by(() => {
    const result: OutlineNode[] = [];
    const visit = (items: OutlineNode[]) => { for (const node of items) { result.push(node); visit(node.children); } };
    visit(nodes); return result;
  });

  let marked=$state<string[]>([]);
  let anchor="";
  const markedNodes=$derived(flattened.filter(node=>marked.includes(key(node))));
  const editable=(node:OutlineNode)=>removable(node) && !node.path.includes("@caller");
  function extendSelection(event:MouseEvent | KeyboardEvent,node:OutlineNode){
    const id=key(node);
    const compatible = (other: OutlineNode) => editable(other) && diskEntry(other) === diskEntry(node);
    if(!(event.shiftKey || event.ctrlKey || event.metaKey) || !editable(node)){
      marked=[];anchor=id;return false;
    }
    if(event.shiftKey){
      const b=rowAt.get(id)!;
      const start=rowAt.get(anchor || cursor);
      const first=start===undefined ? undefined : rows[start]?.node;
      const a=first && diskEntry(first)===diskEntry(node) ? start! : b;
      marked=rows.slice(Math.min(a,b),Math.max(a,b)+1).flatMap(row=>row.node && compatible(row.node)?[row.id]:[]);
    }else{
      const previousNode = rows[rowAt.get(cursor) ?? -1]?.node;
      const previous=marked.length ? markedNodes.filter(compatible).map(key) : (previousNode && compatible(previousNode)?[key(previousNode)]:[]);
      marked=previous.includes(id)?previous.filter(k=>k!==id):[...previous,id];
      anchor=id;
    }
    pointAt(id);return true;
  }
  async function deleteMarked(){
    if(removing || (!current && !markedNodes.every(diskEntry)))return;
    removing=true;
    try{ await onRemoveMany(markedNodes); marked=[]; }
    finally {removing=false;focusTree();}
  }
  function begin(event: PointerEvent, node: OutlineNode) {
    movedPointer = false;
    if(event.shiftKey || event.metaKey || event.ctrlKey)return;
    if (node.kind === "customCode" || event.button !== 0 || !current || !(movable(node) || (onMoveToFolder && foldable(node)))) return;
    pending = { node, x: event.clientX, y: event.clientY, id: event.pointerId };
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  }
  function movePointer(event: PointerEvent) {
    if (!pending || event.pointerId !== pending.id) return;
    if (!dragging && Math.hypot(event.clientX - pending.x, event.clientY - pending.y) < 5) return;
    dragging = pending.node; movedPointer = true;
    event.preventDefault();
    pointer = { x: event.clientX, y: event.clientY };
    const under = document.elementFromPoint(event.clientX, event.clientY);
    if (foldable(dragging)) { aimAtFolder(dragging, under); scrollNear(under, event.clientY); return; }
    const element = under?.closest<HTMLElement>("[data-outline-path]");
    const node = flattened.find(node => key(node) === element?.dataset.outlinePath);
    if (!element || !node || !current) { drop = null; return; }
    const rect = element.getBoundingClientRect();
    const fraction = (event.clientY - rect.top) / rect.height;
    const inside = fraction >= .18 && fraction <= .82 && accepts(dragging, node, "inside");
    const placement: Placement = inside ? "inside" : fraction < .5 ? "before" : "after";
    // Let the move handler explain a cross-file drop.
    drop = ((dragging.file ?? "") !== (node.file ?? "") && node.kind === "flow") || accepts(dragging, node, placement) ? { key: key(node), placement } : null;
    scrollNear(element, event.clientY);
  }
  function scrollNear(element: Element | null, y: number) {
    const scroller = element?.closest<HTMLElement>(".tree");
    if (!scroller) return;
    const bounds = scroller.getBoundingClientRect();
    if (y < bounds.top + 30) scroller.scrollTop -= 12;
    if (y > bounds.bottom - 30) scroller.scrollTop += 12;
  }
  /** The folder under the pointer, within the section of what is dragged: that of the folder's
   *  row or of the item there, none at the section's heading or an item outside a folder. */
  function aimAtFolder(source: OutlineNode, under: Element | null) {
    const section = sectionOf(source);
    drop = null; folderDrop = null;
    const aim = (folder: string, rowId: string) => {
      if (folderItems(source).every(node => folderKey(folderOf(node)) === folderKey(folder))) return;
      folderDrop = folder;
      drop = { key: rowId, placement: "inside" };
    };
    if (under?.closest<HTMLElement>("[data-section]")?.dataset.section === section) return aim("", sectionRowId(section));
    let index = rowAt.get(under?.closest<HTMLElement>("[data-outline-path]")?.dataset.outlinePath ?? "") ?? -1;
    while (index >= 0 && rows[index].node?.kind !== FOLDER_ROW && rows[index].parent >= 0) index = rows[index].parent;
    const row = rows[index];
    if (row?.node?.kind === FOLDER_ROW && row.node.section === section) aim(row.node.detail, row.id);
    else if (row && !row.node && row.id === sectionRowId(section)) aim("", row.id);
  }
  /** What moves with `node`: the marked items when it is one of them. */
  const folderItems = (node: OutlineNode) => marked.includes(key(node)) ? markedNodes.filter(foldable) : [node];
  function release(event: PointerEvent) {
    if (!pending || event.pointerId !== pending.id) return;
    if (dragging && foldable(dragging)) {
      const items = folderItems(dragging), folder = folderDrop;
      cancel(); focusTree();
      if (folder !== null && current) { marked = []; void onMoveToFolder?.(items, folder); }
      return;
    }
    const target = flattened.find(node => key(node) === drop?.key);
    const moved = !!(dragging && target && drop && current);
    let done: void | Promise<void> = undefined;
    if (dragging && target && drop && current) {
      done = onMove(dragging, target, drop.placement);
      if (drop.placement === "inside") expanded[openKey(target)] = true;
    }
    if (dragging) {
      // The moved element has a new key, which can be the one the selection had: once the
      // move is done the cursor goes where the selection says it went.
      apply(afterDrag(cursorState(), key(dragging), moved));
      focusTree();
      if (moved) void Promise.resolve(done).then(() => apply(followSelection(cursorState(), selected)));
    }
    pending = null; dragging = null; drop = null;
  }
  function cancel() { pending = null; dragging = null; drop = null; folderDrop = null; }
  let expanded = $state<Record<string, boolean>>({});
  // Rows ask for their node's key many times per update: computed once per node object.
  const keys = new WeakMap<OutlineNode, string>();
  const key = (node: OutlineNode) => { let found = keys.get(node); if (found === undefined) { found = nodeKey(node); keys.set(node, found); } return found; };
  /** What a row's expanded state is kept by: its row identity across checks (moves keep it),
   * else its place. */
  const openKey = (node: OutlineNode) => node.uid !== undefined ? `#${node.uid}` : key(node);
  /** Flag colours on elements in a list (and inside them): for a section or group heading. */
  const flagsIn = (items: OutlineNode[]) => [...new Set(items.flatMap((node) => [...(flags[key(node)]?.colors ?? []), ...(flags[key(node)]?.inside ?? [])]))];
  // Flows start collapsed (a project can hold many large ones); tests and profiles show their parts.
  const isOpen = (node: OutlineNode, depth: number) => expanded[openKey(node)] ?? (depth === 0 && !["folder","sharedGroup","flow",FOLDER_ROW].includes(node.kind));
  /** Profiles, Shared and Files start collapsed until opened or a child is selected. */
  const sectionOpen = (id: string) => expanded[sectionRowId(id)] ?? !["profiles", "shared", "files"].includes(id);
  // Going to an element (palette, flags, search) reveals it, through collapsed ancestors, its
  // collapsed section and its group under Shared. Once per selection: collapsing the branch of
  // the selected element afterwards stays collapsed.
  let revealed = "";
  $effect(() => {
    const target = selected, items = displayed;
    if (!target || target === revealed) return;
    const reveal = (list: OutlineNode[]): boolean => list.some(node => {
      if (key(node) === target) return true;
      if (reveal(node.children)) { expanded[openKey(node)] = true; return true; }
      return false;
    });
    const top = items.find(node => reveal([node]));
    if (!top) return;
    revealed = target;
    const section = sectionOf(top);
    expanded[`section:${section}`] = true;
    // The folders around it, outermost first.
    const folder = foldable(top) ? folderKey(folderOf(top)) : "";
    if (folder) folder.split("/").forEach((_, i, parts) => { expanded[["@folder", section, ...parts.slice(0, i + 1)].join("/")] = true; });
    if (section === "shared" && (top.kind === "headerProfile" || top.kind === "fragment")) {
      const shared = group(top.kind === "headerProfile" ? "headers" : "transactions", "", top.kind);
      expanded[openKey(shared)] = true;
    }
  });
  // Rows are kept open by uid: forget those of rows that are gone, but not of the items of a file
  // a check could not read (`remembered`): they come back with their uids.
  $effect(() => {
    const live = uidsOf(nodes, remembered);
    const current = untrack(() => expanded);
    const dead = Object.keys(current).filter(name => name.startsWith("#") && !live.has(Number(name.slice(1))));
    if (dead.length) untrack(() => { for (const name of dead) delete expanded[name]; });
  });
  // --- The keyboard. The tree itself holds the focus (one tab stop); the row under the cursor is
  // named by aria-activedescendant. The visible rows are derived once per change of the tree or
  // of what is open, not per key press.
  const instance = Math.random().toString(36).slice(2, 8);
  let treeElement = $state<HTMLDivElement>();
  let cursor = $state(untrack(() => selected));
  /** The row last handed to onSelect, to tell a selection made elsewhere from our own. */
  let committed = untrack(() => selected);
  /** Whether the next selection moves the cursor even when it is the row last handed over. */
  let follow = false;
  const cursorState = (): Cursor => ({ cursor, committed, follow });
  function apply(next: Cursor) { cursor = next.cursor; committed = next.committed; follow = next.follow; }
  let timer: ReturnType<typeof setTimeout> | undefined;
  let removing = false;
  const rows = $derived(visibleRows(sections.map((section) => ({ id: section.id, nodes: section.nodes })), { key, isOpen, sectionOpen }));
  const rowAt = $derived(new Map(rows.map((row, index) => [row.id, index])));
  const domId = (id: string) => `ot-${instance}-${rowAt.get(id) ?? "x"}`;
  // A selection made elsewhere (palette, search, the editor) moves the cursor with it.
  $effect(() => {
    const target = selected;
    untrack(() => apply(followSelection(cursorState(), target)));
  });
  onDestroy(() => clearTimeout(timer));
  const focusTree = () => treeElement?.focus({ preventScroll: true });
  /** The keyboard in the tree, with the cursor on the selected element (after an undo). */
  export function focusSelection() {
    apply(followSelection({ ...cursorState(), follow: true }, selected));
    if (rowAt.has(cursor)) reveal(cursor);
    focusTree();
  }
  /** Every flow shows collapsed (after an import, which can bring many large flows). */
  export function collapseFlows() {
    for (const node of displayed) if (node.kind === "flow") expanded[openKey(node)] = false;
  }
  /** The cursor goes where the pointer clicked, and the keys work from there. */
  function pointAt(id: string) { clearTimeout(timer); timer = undefined; cursor = id; committed = id; focusTree(); }
  function onTreeFocus(event: FocusEvent) {
    if (event.target === treeElement && !rowAt.has(cursor)) cursor = rowAt.has(selected) ? selected : rows[0]?.id ?? "";
  }
  // The rows' own buttons are not tab stops; where a click puts the focus on one, it goes to the tree.
  function bounceFocus(event: FocusEvent) {
    const target = event.target as HTMLElement;
    if (target !== treeElement && target.matches?.("button[tabindex='-1']")) focusTree();
  }
  function reveal(id: string) {
    void tick().then(() => {
      const element = document.getElementById(domId(id));
      (element?.querySelector(":scope > .item") ?? element)?.scrollIntoView({ block: "nearest", behavior: "instant" });
    });
  }
  /** Shows the row in the editor, like a click does. */
  function commit(id: string) {
    clearTimeout(timer); timer = undefined;
    const node = rows[rowAt.get(id) ?? -1]?.node;
    if (!node || ["folder","sharedGroup",FOLDER_ROW].includes(node.kind)) return;
    committed = id;
    return choose(node);
  }
  /** Selects the element of a row. A row of code selects its first statement, which shows its
   *  code; the cursor stays on the row and the row stays closed. */
  function choose(node: OutlineNode) {
    if (node.kind !== CODE_ROW) return onSelect(node);
    const first = node.children[0];
    revealed = committed = key(first);
    return onSelect(first);
  }
  /** While keys are held the cursor moves at once and the editor catches up when it rests: a
   * big step or a file switch per repeat would make the keys lag. */
  function moveTo(index: number) {
    const row = rows[index];
    if (!row) return;
    cursor = row.id;
    reveal(row.id);
    clearTimeout(timer);
    timer = setTimeout(() => { timer = undefined; void commit(row.id); }, 60);
  }
  function setOpen(index: number, open: boolean) {
    const row = rows[index];
    if (row) expanded[row.node ? openKey(row.node) : row.id] = open;
  }
  async function removeAtCursor(index: number) {
    const node = rows[index]?.node;
    if (node?.kind === FOLDER_ROW) { if (current) void onRemoveFolder?.(node); return; }
    if (!node || (!current && !diskEntry(node)) || !removable(node) || removing) return;
    removing = true;
    const before = rows;
    clearTimeout(timer); timer = undefined;
    try {
      // The same action as the menu's Delete, with its question for a file.
      await onRemove(node);
      await tick();
      if (rows.length >= before.length || rows.some((row) => row.node === node)) return;
      const target = rowAfterRemove(before, index, rows);
      if (target >= 0) { moveTo(target); await commit(rows[target].id); }
    } finally { removing = false; focusTree(); }
  }
  function onTreeKey(event: KeyboardEvent) {
    // Keys of something inside the tree (a field) are its own.
    if (event.target !== treeElement) return;
    if (askShortcut(event) && onAsk) {
      const node = rows[rowAt.get(cursor) ?? -1]?.node;
      if (!node || !("source" in node)) return;
      event.preventDefault();
      const bounds = document.getElementById(domId(cursor))?.querySelector(".item")?.getBoundingClientRect();
      if (!event.repeat && bounds) onAsk(node, bounds.left + 12, bounds.bottom);
      return;
    }
    const shortcut = event.key.toLowerCase();
    if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && (shortcut === "d" || shortcut === "t")) {
      event.preventDefault();
      event.stopPropagation();
      const node = rows[rowAt.get(cursor) ?? -1]?.node;
      if (!current || !node || event.repeat || dragging || pending || marked.length > 1) return;
      if (shortcut === "d" && canDuplicate(node)) onDuplicate?.(node);
      if (shortcut === "t" && node.path[0] === "@ts" && node.disabled !== "child") onToggle?.(node);
      return;
    }
    // Undo and redo of plan edits work here as in the editor.
    const history = undoKey(event);
    if (history) {
      event.preventDefault();
      if (!dragging && onUndo) void onUndo(history === "redo");
      return;
    }
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const index = rowAt.get(cursor) ?? -1;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      // Not while a row is held: the move would then work on the paths of before the delete.
      if (!event.repeat && !pending && !dragging) { if(marked.length)void deleteMarked();else void removeAtCursor(index); }
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const row = rows[index];
      if (!row) return;
      if (row.node?.kind === "result") onOpenResult?.(row.node);
      else if (row.node && !["folder","sharedGroup",FOLDER_ROW].includes(row.node.kind)) void commit(row.id);
      else if (row.open !== null) setOpen(index, !row.open);
      return;
    }
    if (!["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const action = keyAction(rows, index, event.key);
    if (action?.type === "move") {
      const next = rows[action.to];
      if (event.shiftKey && diskEntry(rows[index]?.node) && next?.node && diskEntry(next.node) && editable(next.node)) {
        if (!marked.length) anchor = cursor;
        extendSelection(event, next.node);
        reveal(next.id);
      } else { marked=[];anchor=next.id;moveTo(action.to); }
    }
    else if (action) setOpen(index, action.type === "open");
  }

  const icons: Record<string, string> = {
    result: "▥", sharedGroup: "◫",
    headerProfile: "≡",
    file: "▫",
    folder: "▸",
    profile: "●",
    request: "→", udpSend: "→", udpReceive: "←", custom: "◇", auth: "⚿",
    transaction: "▣",
    parallel: "⇉",
    background: "⇢",
    retry: "⟲",
    repeat: "↻",
    while: "↻",
    if: "?",
    forEach: "∀",
    include: "⤷",
    csv: "▤",
    set: "=",
    script: "ƒ",
  };
</script>

<svelte:window onpointermove={movePointer} onpointerup={release} onpointercancel={cancel} onblur={cancel} onresize={() => menu = null} onkeydown={(event) => { if (event.key === "Escape") { cancel(); menu = null; } }} />

<div class="outline-tree" role="tree" aria-multiselectable="true" tabindex="0" aria-label="Plan explorer" aria-activedescendant={rowAt.has(cursor) ? domId(cursor) : undefined} bind:this={treeElement} onkeydown={onTreeKey} onfocus={onTreeFocus} onfocusin={bounceFocus} oncontextmenu={(event) => context(event, null)}>
  {#each sections as section (section.id)}
    {@const open = sectionOpen(section.id)}
    <div class="section" data-section={section.id} class:drop-inside={drop?.key === sectionRowId(section.id)} data-project-folder={section.id==="files" ? "" : undefined} oncontextmenu={(event)=>context(event,null,["tests","flows","profiles"].includes(section.id)?section.id as Entity:null)} class:cursor={cursor === sectionRowId(section.id)} role="treeitem" tabindex="-1" id={domId(sectionRowId(section.id))} aria-level={1} aria-selected={cursor === sectionRowId(section.id)} aria-expanded={section.nodes.length ? open : undefined}>
      <button class="section-head ghost" tabindex="-1" onclick={() => { marked=[];anchor="";pointAt(sectionRowId(section.id)); expanded[`section:${section.id}`] = !open; }}><span class="caret">{open ? "▾" : "▸"}</span>{section.label}{#if !open}{@render inside(flagsIn(section.id === "shared" ? section.nodes.flatMap((g) => g.children) : section.nodes))}{/if}<span class="count">{section.count}</span></button>
      {#if section.id === "flows"}<button class="ghost view-toggle" class:on={mode === "code"} aria-pressed={mode === "code"} aria-label="Show all code" title={mode === "code" ? "Showing all code: click to show the steps, with code kept quiet" : "Showing the steps: click to show all code"} onclick={toggleMode}><svg viewBox="0 0 16 16" aria-hidden="true"><path d="m5.5 4-4 4 4 4m5-8 4 4-4 4"/></svg></button>{/if}
      {#if ["flows","tests","profiles"].includes(section.id)}<button class="ghost" aria-label={"Add to "+section.label} onclick={()=>onEntity(section.id as Entity)}>+</button>{/if}
    </div>
    {#if open}{#if section.nodes.length || section.id === "shared"}{@render branch(section.nodes, 0)}{:else}<p class="section-empty">None yet</p>{/if}{/if}
  {/each}
</div>
{#snippet branch(items: OutlineNode[], depth: number, quietParent = false)}
  <ul role={depth === 0 ? "none" : "group"}>
    {#each items as node (node.uid ?? key(node))}
      {@const mark = flags[key(node)]}
      {@const shown = shownChildren(node)}
      {@const quiet = quietParent || !!node.quiet}
      <li role="treeitem" tabindex="-1" id={domId(key(node))} aria-level={depth + 2} aria-selected={marked.length ? marked.includes(key(node)) : cursor === key(node)} aria-expanded={shown.length ? isOpen(node, depth) : undefined}>
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div class="item" data-project-folder={node.path[0]==="@file" ? node.kind==="folder" ? node.file : (node.file ?? "").split("/").slice(0,-1).join("/") : undefined} class:disabled-step={!!node.disabled} class:quiet class:flagged={!!mark?.colors.length} style:--flag={mark?.colors[0]} class:selected={marked.length ? marked.includes(key(node)) : cursor === key(node)} class:dragging={dragging && key(dragging) === key(node)} class:drop-before={drop?.key === key(node) && drop.placement === "before"} class:drop-after={drop?.key === key(node) && drop.placement === "after"} class:drop-inside={drop?.key === key(node) && drop.placement === "inside"} data-outline-path={key(node)} oncontextmenu={(event) => context(event, node)}>
          {#if shown.length}
            <button class="disclosure ghost" tabindex="-1" style:margin-left="{3 + depth * 9}px" aria-label="{isOpen(node, depth) ? 'Collapse' : 'Expand'} {node.label}" aria-expanded={isOpen(node, depth)} onclick={() => { marked=[];anchor=key(node);pointAt(key(node)); expanded[openKey(node)] = !isOpen(node, depth); }}>{isOpen(node, depth) ? "▾" : "▸"}</button>
          {:else}<span class="spacer" style:margin-left="{3 + depth * 9}px"></span>{/if}
          <button draggable={false} onpointerdown={(event) => begin(event, node)} class="row ghost" tabindex="-1" class:top={depth === 0} aria-current={selected === key(node) ? "true" : undefined} onclick={(event) => { if (movedPointer && event.detail !== 0) return; if(extendSelection(event,node))return; pointAt(key(node)); if (["folder","sharedGroup",FOLDER_ROW].includes(node.kind)) expanded[openKey(node)] = !isOpen(node, depth); else void choose(node); }} ondblclick={() => { if (node.kind === "result") onOpenResult?.(node); else if (shown.length && node.kind !== "folder" && node.kind !== FOLDER_ROW) expanded[openKey(node)] = !isOpen(node, depth); }} title={`${node.label}${node.detail ? ' · ' + node.detail : ''}${node.wrapper ? ' · in code: ' + node.wrapper : ''}${node.via ? ' · written in ' + node.via.join(' › ') : ''}${node.kind === CODE_ROW && node.quiet ? ' · ' + node.children.length + ' statements of code' : ''}`}>
            <span class="icon {lookFor(node)}" aria-hidden="true">{#if node.kind === "think"}
              <svg viewBox="0 0 16 16" class="outline-icon"><circle cx="8" cy="8" r="6"/><path d="M8 4.5V8l2.5 1.5"/></svg>
            {:else if ["customCode", "code"].includes(lookFor(node))}
              <svg viewBox="0 0 16 16" class="outline-icon"><path d="m5.5 4-4 4 4 4m5-8 4 4-4 4"/></svg>
            {:else if node.kind === FOLDER_ROW}<svg viewBox="0 0 16 16" class="outline-icon"><path d="M1.8 4.2c0-.7.5-1.2 1.2-1.2h3.1l1.5 1.7H13c.7 0 1.2.5 1.2 1.2v6c0 .7-.5 1.2-1.2 1.2H3c-.7 0-1.2-.5-1.2-1.2z"/></svg>
            {:else if node.kind === "profile"}<svg viewBox="0 0 16 16" aria-hidden="true"><g fill="none" stroke="currentColor" stroke-width="1.5"><path d="M2 4h12M2 8h12M2 12h12"/><path stroke-width="3" d="M5 2v4m6 0v4m-5 0v4"/></g></svg>{:else if node.kind === "flow"}<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="4.6" r="3"/><path d="M2.2 14.5c0-3.3 2.6-5.4 5.8-5.4s5.8 2.1 5.8 5.4z"/></svg>{:else if node.kind === "test"}<svg viewBox="0 0 22 16" class="people" aria-hidden="true"><circle cx="4.6" cy="5.6" r="2.2"/><path d="M.6 14.5c0-2.6 1.7-4.2 4-4.2 1 0 1.9.3 2.6.9-.9 1-1.4 2.1-1.5 3.3z"/><circle cx="17.4" cy="5.6" r="2.2"/><path d="M21.4 14.5c0-2.6-1.7-4.2-4-4.2-1 0-1.9.3-2.6.9.9 1 1.4 2.1 1.5 3.3z"/><circle cx="11" cy="4.4" r="2.8"/><path d="M6.4 14.5c0-3 2-5 4.6-5s4.6 2 4.6 5z"/></svg>{:else}{icons[lookFor(node)] ?? "·"}{/if}</span>
            <span class="label">{node.label}</span>{#if node.via}<span class="via" title={"Written in " + node.via.join(" › ")}>{node.via.join(" › ")}</span>{/if}{#if node.wrapper}<span class="wrapper">{node.wrapper}</span>{/if}{#if node.kind === "profile" && node.detail === "default"}<span class="default-mark" title="Used by validation and by tests and flows that name no profile">default</span>{/if}{#if mark?.colors.length}<span class="flag" role="img" aria-label="Flagged">{#each mark.colors as color}<span style:color={color}>⚑</span>{/each}</span>{/if}{#if !shown.length || !isOpen(node, depth)}{@render inside(["sharedGroup", "customCode"].includes(node.kind) ? flagsIn(node.children) : mark?.inside ?? [])}{/if}
            {#if node.kind === FOLDER_ROW}{#if !isOpen(node, depth)}{@render inside(flagsIn(itemsIn(node)))}{/if}<span class="count">{itemsIn(node).length || "empty"}</span>{:else if shown.length}<span class="count">{shown.length}</span>{:else if node.kind === "result"}<span class="count">{node.detail}</span>{:else if node.kind === "think" && node.detail}<span class="count" title="Average pause">{node.detail}</span>{/if}
          </button>
          {#if node.kind===FOLDER_ROW}<button class="ghost" aria-label={"Add to "+node.label} onclick={()=>onEntity(node.section as Entity,node.detail)}>+</button>{/if}
          {#if node.kind==="sharedGroup"}<button class="ghost" aria-label={"Add to "+node.label} onclick={()=>onEntity(node.detail as Entity)}>+</button>{/if}
        </div>
        {#if shown.length && isOpen(node, depth)}{@render branch(shown, depth + 1, quiet)}{/if}
      </li>
    {/each}
  </ul>
{/snippet}

{#snippet inside(colors: string[])}{#if colors.length}<span class="flag-inside" role="img" aria-label="Contains flagged elements" title="Contains flagged elements">{#each colors as color}<span style:background={color}></span>{/each}</span>{/if}{/snippet}

{#if dragging}<div class="drag-preview" style:left="{pointer.x + 16}px" style:top="{pointer.y + 16}px">{foldable(dragging) ? (folderDrop === null ? "Choose a folder" : folderDrop ? `Into ${folderDrop.replaceAll("/", " / ")}` : "Out of its folder") : drop ? `${drop.placement === "inside" ? "Into" : drop.placement === "before" ? "Before" : "After"} ${flattened.find(node => key(node) === drop?.key)?.label}` : "Choose a destination"}</div>{/if}

{#if menu}
  <button class="menu-backdrop" aria-label="Close add menu" onclick={() => menu = null} oncontextmenu={(event) => { event.preventDefault(); menu = null; }}></button>
  <div class="add-menu" class:wide={functionsOpen} bind:this={menuElement} role="dialog" aria-label="Add plan element" style:left="{menu.x}px" style:--menu-left="{menu.x}px" style:--menu-top="{menu.y}px">
    <strong>{menu.node?.label ?? "Plan"}</strong>
    {#if onAsk && menu.node && "source" in menu.node}
      <button onclick={(e)=>{if(menu?.node)onAsk?.(menu.node,e.clientX || menu.x,e.clientY || menu.y);menu=null;}}>Ask Agent…<kbd>{navigator.platform.includes("Mac") ? "⌘J" : "Ctrl+J"}</kbd></button>
    {/if}
    {#if onValidate && !menuFolder && (menu.node?.kind==="flow" || menuSection==="flows")}
      <button disabled={!current} onclick={()=>{onValidate?.(menu?.node?.detail || "all-sequential");menu=null;}}>Validate</button>
    {/if}
    {#if onNewFile && folderTarget!==null}<button onclick={()=>{onNewFile?.(folderTarget!);menu=null}}>New file…</button>{/if}
    {#if onFolder && folderTarget!==null}<button onclick={()=>{onFolder?.(folderTarget!);menu=null}}>New directory…</button>{/if}
    {#if onRename && !markedNodes.length && renamable(menu.node)}<button onclick={()=>{if(menu?.node)onRename?.(menu.node);menu=null;}}>Rename…</button>{/if}
    {#if menuSection}<button onclick={()=>{if(menuSection)onEntity(menuSection,menuFolder?.detail);menu=null;}}>Add to {menuFolder?.label ?? menuSection}…</button>{/if}
    {#if onNewFolder && menuSection && FOLDER_SECTIONS.includes(menuSection)}<button onclick={()=>{onNewFolder?.(menuSection as FolderSection,menuFolder?.detail ?? "");menu=null;}}>New folder…</button>{/if}
    {#if menuFolder}
      <button disabled={!current} onclick={()=>{if(menuFolder)onRenameFolder?.(menuFolder);menu=null;}}>Rename folder…</button>
      <button class="danger" disabled={!current} onclick={()=>{if(menuFolder)void onRemoveFolder?.(menuFolder);menu=null;}}>Delete folder…</button>
    {/if}
    {#if onMoveToFolder && menu.node && foldable(menu.node)}<button disabled={!current} onclick={()=>{if(menu?.node)void onMoveToFolder?.(folderItems(menu.node));menu=null;}}>Move to folder…</button>{/if}
    {#if menu.node?.kind === "profile"}<button disabled={!current} onclick={()=>{if(menu?.node)onCsv(menu.node);menu=null;}}>Add CSV file…</button>{/if}
    {#if menu.node?.kind === "profile" && menu.node.detail !== "default"}<button disabled={!current} onclick={()=>{if(menu?.node)onDefaultProfile(menu.node);menu=null;}}>Set as default profile</button>{/if}
    {#if menu.node?.kind === "profile" && onDuplicate}<button disabled={!current} onclick={()=>{if(menu?.node)onDuplicate(menu.node);menu=null;}}>Duplicate profile</button>{/if}
    {#if menu.node && scriptActions}{#each scriptActions(menu.node) as action (action.label)}<button disabled={!current} onclick={()=>{action.run();menu=null;}}>{action.label}</button>{/each}{/if}
    {#if menu.node?.kind === "transaction" && onExtract}<button disabled={!current} onclick={()=>{if(menu?.node)onExtract(menu.node);menu=null;}}>Extract to function</button>{/if}
    {#if markedNodes.length}<button class="danger" disabled={!current && !markedNodes.every(diskEntry)} onclick={()=>{menu=null;void deleteMarked();}}>Delete selected ({markedNodes.length})</button>{:else if removable(menu.node)}<button class="danger" disabled={!current && !diskEntry(menu.node)} onclick={()=>{if(menu?.node)onRemove(menu.node);menu=null;}}>{menu.node?.kind === "folder" ? "Delete directory…" : menu.node?.kind === "file" || !menu.node?.path.length ? "Delete file…" : "Delete"}<kbd>⌫</kbd></button>{/if}
    {#if onToggle && menu.node?.path[0] === "@ts" && ["flow","request","transaction","udpSend","udpReceive"].includes(menu.node.kind)}
      <button disabled={!current || menu.node.disabled === "child"} onclick={()=>{if(menu?.node) onToggle(menu.node);menu=null;}}>
        {menu.node.disabled ? "Enable" : "Disable"} {menu.node.kind} <kbd>{navigator.platform.includes("Mac") ? "⌘" : "Ctrl+"}T</kbd>
      </button>
    {/if}
    {#if onDuplicate && (canDuplicate(menu.node) || menu.node?.kind === "test" || menu.node?.kind === "flow")}<button disabled={!current} onclick={()=>{if(menu?.node)onDuplicate(menu.node);menu=null;}}>Duplicate{#if canDuplicate(menu.node)} <kbd>{navigator.platform.includes("Mac") ? "⌘" : "Ctrl+"}D</kbd>{/if}</button>{/if}
    {#if menu.node && !menuFolder}<button onclick={()=>{if(menu?.node)onToggleFlag(menu.node);menu=null;}}>Toggle flag</button>{/if}
    {#if menu.node && !menu.node.disabled}
      {@const kind = matchKindFor(menu.node.kind)}
      {#if kind}<button disabled={!current} onclick={() => add(kind)}>Add {matchLabels[kind]}</button>{/if}
    {/if}
    {#if menu.node && isMatchKind(menu.node.kind) && !menu.node.disabled}
      <button disabled={!current} onclick={() => add("code")}>Add TypeScript code</button>
    {/if}
    {#if canInsert(menu.node)}
      <div class="element-groups">
        <details name="insertion-category">
          <summary>Samplers</summary>
          <button disabled={!current} onclick={() => add("request")}>HTTP request</button>
          <button disabled={!current} onclick={() => add("custom")}>Custom sampler</button>
          {#each samplerProtocols as protocol (protocol.title)}
            <details class="sampler-protocol" name="sampler-protocol">
              <summary>{protocol.title}</summary>
              {#each protocol.items as [kind, label]}
                <button disabled={!current} onclick={() => add(kind)}>{label}</button>
              {/each}
            </details>
          {/each}
        </details>
        {#each stepGroups as group}
          <details name="insertion-category"><summary>{group.title}</summary>
          {#each group.items as [kind, label]}<button disabled={!current} onclick={() => add(kind)}>{label}</button>{/each}</details>
        {/each}
        {#if onAddFunction}
          <details name="insertion-category" ontoggle={(event) => { functionFilter = ""; functionsOpen = event.currentTarget.open; }}>
            <summary>Functions{#if functions.length}<span class="count">{functions.length}</span>{/if}</summary>
            {#if !functions.length}
              <span class="dim function-hint">No functions yet. Add one under Shared → Functions, or import an OpenAPI document.</span>
            {:else}
              {#if functions.length > 8}<input class="function-filter" type="search" placeholder="Filter functions" aria-label="Filter functions" bind:value={functionFilter} />{/if}
              <div class="function-list">
                {#each offered as fn (`${fn.file}:${fn.label}`)}
                  <button disabled={!current || (!!menu.node && within(menu.node, fn))} title={`${fn.label} · ${fn.file || manifestFile}`} onclick={() => addFunction(fn)}>{fn.label}</button>
                {:else}<span class="dim function-hint">No function matches.</span>{/each}
              </div>
            {/if}
          </details>
        {/if}
      </div>
    {:else if !menu.node && !menuSection}<span class="dim">Right-click a flow or step to add elements to it.</span>{/if}
  </div>
{/if}

<style>
  .element-groups { border-top:1px solid var(--line);margin-top:6px;padding-top:4px; }
  .element-groups summary { cursor:pointer;padding:5px 8px;font-weight:600; }
  .element-groups details button { display:block;width:100%;text-align:left;padding-left:24px; }
  .sampler-protocol { margin-left:16px; }
  .element-groups summary .count { margin-left:6px;font-weight:400;opacity:.6; }
  .function-list { max-height:260px;overflow-y:auto;overscroll-behavior:contain; }
  /* Wide enough for most names, within the window; a longer name takes a second line. */
  .add-menu.wide { width:min(460px, calc(100vw - var(--menu-left) - 8px)); }
  /* The whole name, on as many lines as it takes: names of an imported API are long. */
  .element-groups details .function-list button { overflow-wrap:anywhere;white-space:normal; }
  .function-filter { width:calc(100% - 32px);margin:2px 8px 4px 24px; }
  .function-hint { display:block;padding:4px 8px 4px 24px; }
  .flag { display: inline-flex; gap: 1px; flex: none; }
  .flag-inside { display: inline-flex; gap: 2px; flex: none; }
  .flag-inside span { width: 5px; height: 5px; border-radius: 50%; opacity: .75; }
  .item.flagged:not(.selected) { background: color-mix(in srgb, var(--flag) 13%, transparent); }
  .item.flagged:not(.drop-before):not(.drop-after) { box-shadow: inset 3px 0 var(--flag); }
  .menu-backdrop { position: fixed; inset: 0; z-index: 199; background: transparent; border: 0; border-radius: 0; }
  .add-menu {
    position: fixed;
    z-index: 200;
    top: var(--menu-top);
    display: flex;
    flex-direction: column;
    width: 250px;
    max-height: calc(100vh - var(--menu-top) - 4px);
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 8px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: 0 8px 30px #0006;
  }
  .add-menu > * { flex-shrink: 0; }
  .add-menu button { justify-content: flex-start; border: 0; padding: 5px 8px; }
  .add-menu strong { padding: 4px 8px; }
  .add-menu :global(.dropdown) { max-width: 100%; }
  .outline-tree:focus { outline: none; }
  .outline-tree:focus-visible .item.selected, .outline-tree:focus-visible .section.cursor { outline: 1px solid var(--accent); outline-offset: -1px; }
  .section { display:flex; align-items:center; }
  .section.cursor { background: var(--select); }
  li:focus, .section:focus { outline: none; }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .row {
    flex: 1;
    min-width: 0;
    justify-content: flex-start;
    border-radius: 0;
    padding-top: 3px;
    padding-bottom: 3px;
    padding-right: 8px;
    gap: 7px;
  }

  .item:hover {
    background: var(--raised);
    border-color: transparent;
  }

  .item .row:hover, .item .disclosure:hover { background: transparent; }

  .item.selected, .item.selected:hover {
    background: var(--select);
  }

  .row.top {
    font-weight: 600;
    margin-top: 4px;
  }

  .icon {
    width: 14px;
    text-align: center;
    color: var(--dim);
    flex: none;
  }

  .icon.request {
    color: var(--accent);
  }

  .icon.transaction,
  .icon.flow {
    color: var(--warn);
  }

  .icon.test {
    color: var(--ok);
    width: 19px;
  }

  .icon svg { display: block; width: 13px; height: 13px; margin: 0 auto; fill: currentColor; }
  .icon svg.outline-icon { fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
  .icon svg.people { width: 19px; height: 14px; }
  .default-mark { font-size: 10px; color: var(--accent); border: 1px solid var(--line); border-radius: 8px; padding: 0 5px; font-weight: 400; }
  .add-menu .danger { color: var(--bad); }
  .add-menu kbd { margin-left: auto; }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /* The code around a native call (`→ request · .text()`): yields its room to the label first. */
  .wrapper { flex: 0 100 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--dim); font-family: var(--mono); font-size: 11px; }

  /* The breadcrumb of a step lifted out of wrappers: `closeSocket › try`. */
  .via { flex: 0 100 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--dim); font-size: 11px; }
  .via::before { content: "in "; }
  /* Plain code in the steps view: there, but out of the way. */
  .quiet .row { color: var(--dim); font-family: var(--mono); font-size: 11px; padding-top: 1px; padding-bottom: 1px; }
  .quiet { min-height: 22px; }
  .quiet .icon { opacity: .7; }
  .view-toggle svg { width: 13px; height: 13px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; display: block; }
  .view-toggle { color: var(--dim); }
  .view-toggle.on { color: var(--accent); }
  .dragging { opacity: .45; }
  .drop-before { box-shadow: inset 0 2px var(--accent); }
  .drop-after { box-shadow: inset 0 -2px var(--accent); }
  .drop-inside { outline: 1px solid var(--accent); outline-offset: -1px; background: var(--select); }
  .disabled-step .row { opacity: 0.55; text-decoration:line-through; }
  .disabled-step .row::after { content:"Off"; font-size:.75em; margin-left:.4em; }
  .row { cursor: grab; touch-action: none; }
  .drag-preview { position: fixed; z-index: 100; pointer-events: none; padding: 6px 10px; background: var(--raised); border: 1px solid var(--accent); border-radius: 5px; box-shadow: 0 4px 16px #0005; max-width: 320px; }
  .item { display: flex; align-items: center; min-height: 29px; }
  .disclosure, .spacer { width: 20px; flex: none; padding: 0; justify-content: center; }
  .disclosure { height: 24px; font-size: 16px; }
  .count { margin-left: auto; color: var(--dim); font-size: 10px; flex: none; }
  .section { display: flex; align-items: center; margin-top: 10px; border-top: 1px solid var(--line); padding-top: 4px; }
  .section-head { flex: 1; justify-content: flex-start; gap: 6px; padding: 4px 8px; font-size: 10px; font-weight: 700; letter-spacing: .06em; text-transform: uppercase; color: var(--dim); border-radius: 0; }
  .section-head .caret { width: 12px; font-size: 14px; text-align: center; }
  .section-empty { margin: 2px 0 4px 34px; color: var(--dim); font-size: 11px; }
</style>
