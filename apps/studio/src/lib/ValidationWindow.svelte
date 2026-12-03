<script lang="ts">
  import { openLocalFind } from "./local-find";
  // The validation window on its own, detached from the Studio window. It holds a copy of the
  // main window's validation state (validation-state.ts): a snapshot when it says hello, then
  // the main window's actions. The copy has the results as light rows; the details of the one
  // that is selected come from the main window when asked for. It never starts the engine
  // itself; the buttons send commands.
  import { onMount } from "svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import { appConfirmation } from "./confirm";
  import ValidationView from "./ValidationView.svelte";
  import { backend, isPreview, type Backend, type Sample } from "./backend";
  import { DetailsCache, emptyReplica, Follower, isDetailsMessage, isPickMessage, isReplyMessage, isSearchMessage, isStateMessage, PendingEdits, RemoteSearch, windowTitle, type ValidationCommand, type Replica, type WireCommand } from "./validation-state";
  import type { RequestEdit } from "./response-actions";
  import { closeSelf, replicaLink, titleValidationWindow, type Link } from "./validation-link";

  let api = $state.raw<Backend | null>(null);
  let copy = $state<Replica>(emptyReplica());
  let pick = $state(-1);
  /** Back in the Studio window: this one shows nothing more. */
  let ended = $state(false);
  let view = $state<ValidationView>();
  let link: Link<WireCommand> | undefined;
  const follower = new Follower(copy, (command) => void link?.send(command));
  const send = (command: ValidationCommand) => follower.send(command);
  // The plan is the main window's: an edit asked for here is made there, and answered.
  const edits = new PendingEdits();
  function requestEdit(edit: RequestEdit) {
    const { command, answer } = edits.ask(edit);
    send(command);
    return answer;
  }
  // A search runs in the main window, where the results are whole: bodies too.
  const searches = new RemoteSearch(send);
  const search = searches.start.bind(searches);
  // The details of the results looked at: `arrived` counts the answers, so that what shows
  // them is drawn again when one comes.
  const cache = new DetailsCache();
  let arrived = $state(0);
  const details = {
    get(row: Sample, index: number): Sample | null {
      void arrived;
      return cache.get(copy.state?.run ?? 0, index, row) ?? null;
    },
    want(_row: Sample, index: number) {
      const command = cache.ask(copy.state?.run ?? 0, index);
      if (command) send(command);
    },
  };

  // Appearance follows the Studio window's choice, also when it changes there.
  import { savedTheme, applyTheme } from "./themes";
  function theme() { applyTheme(savedTheme()); }
  theme();

  onMount(() => {
    let closed = false;
    void backend.then((found) => { api = found; });
    void replicaLink((message) => {
      if (isReplyMessage(message)) { edits.settle(message); return; }
      if (isDetailsMessage(message)) { if (cache.take(message)) arrived++; return; }
      if (isSearchMessage(message)) { searches.take(message); return; }
      if (isPickMessage(message)) { if (message.run === copy.state?.run) view?.pick(message.index); return; }
      if (!isStateMessage(message)) return;
      if (message.kind === "snapshot" && message.pick !== undefined && copy.state === null) pick = message.pick;
      follower.take(message);
    }).then((opened) => {
      if (closed) { opened.close(); return; }
      link = opened;
      // The main window may still be loading: the follower asks until it answers.
      follower.start();
    });
    // A tab of the browser preview says when it goes; the desktop shell tells the main window itself.
    const leaving = () => { if (isPreview) send({ type: "bye" }); follower.stop(); };
    // Brought to the front: the main window sets the target to the flow the user is on there.
    const focused = () => { if (!ended) send({ type: "focus" }); };
    window.addEventListener("pagehide", leaving);
    window.addEventListener("storage", theme);
    window.addEventListener("focus", focused);
    return () => { closed = true; follower.stop(); link?.close(); window.removeEventListener("pagehide", leaving); window.removeEventListener("storage", theme); window.removeEventListener("focus", focused); };
  });

  $effect(() => {
    const title = windowTitle(copy.state?.planName ?? "");
    document.title = title;
    void titleValidationWindow(title).catch(() => {});
  });

  function attach() {
    send({ type: "attach", pick: view?.pickedIndex() ?? -1, run: copy.state?.run ?? 0 });
    // Nothing more is asked of the main window: a late hello would detach it again.
    follower.stop();
    ended = true;
    closeSelf();
  }
  // In the desktop app ⌘↵ and ⌘. are the application menu's, which tells the main window
  // whichever window has the keys: handling them here too would stop a run twice. The browser
  // preview has no menu.
  function keydown(event: KeyboardEvent) {
    if (!isPreview || !(event.metaKey || event.ctrlKey) || !copy.state || ended) return;
    if (event.key === "Enter") { event.preventDefault(); if (!copy.state.running) send({ type: "start" }); }
    else if (event.key === ".") { event.preventDefault(); if (copy.state.running) send({ type: "stop" }); }
  }
</script>

<svelte:window onkeydowncapture={(event) => openLocalFind(event, document.querySelector(".validation[data-local-find]"))} onkeydown={keydown} />

<ConfirmDialog confirmation={appConfirmation} />
<div class="window">
  {#if ended}
    <p class="dim waiting">The validation is shown in the Studio window again. This window can be closed.</p>
  {:else if copy.state}
    <ValidationView bind:this={view} state={copy.state} {api} {send} initialPick={pick} onRequestEdit={requestEdit} {details} {search}>
      {#snippet controls()}
        <button onclick={attach} title="Back into the Studio window as its floating panel">Attach</button>
      {/snippet}
    </ValidationView>
  {:else}
    <p class="dim waiting">Connecting to the Studio window…</p>
  {/if}
</div>

<style>
  .window { height: 100%; background: var(--panel); }
  .waiting { padding: 24px; }
</style>
