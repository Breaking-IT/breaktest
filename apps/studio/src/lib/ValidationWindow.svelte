<script lang="ts">
  // The validation window on its own, detached from the Studio window. It holds a copy of the
  // main window's validation state (validation-state.ts): a snapshot when it says hello, then
  // the main window's actions. It never starts the engine itself; the buttons send commands.
  import { onMount } from "svelte";
  import ValidationView from "./ValidationView.svelte";
  import { backend, isPreview, type Backend } from "./backend";
  import { emptyReplica, isReplyMessage, isStateMessage, PendingEdits, receive, windowTitle, type ValidationCommand, type Replica } from "./validation-state";
  import type { RequestEdit } from "./response-actions";
  import { closeSelf, replicaLink, titleValidationWindow, type Link } from "./validation-link";

  let api = $state.raw<Backend | null>(null);
  let copy = $state<Replica>(emptyReplica());
  let pick = $state(-1);
  let view = $state<ValidationView>();
  let link: Link<ValidationCommand> | undefined;
  const send = (command: ValidationCommand) => link?.send(command);
  // The plan is the main window's: an edit asked for here is made there, and answered.
  const edits = new PendingEdits();
  function requestEdit(edit: RequestEdit) {
    const { command, answer } = edits.ask(edit);
    send(command);
    return answer;
  }

  // Appearance follows the Studio window's choice, also when it changes there.
  function theme() {
    const chosen = localStorage.getItem("bt-theme");
    if (chosen === "light" || chosen === "dark") document.documentElement.dataset.theme = chosen;
    else delete document.documentElement.dataset.theme;
  }
  theme();

  onMount(() => {
    let closed = false;
    let hello: ReturnType<typeof setInterval> | undefined;
    void backend.then((found) => { api = found; });
    void replicaLink((message) => {
      if (isReplyMessage(message)) { edits.settle(message); return; }
      if (!isStateMessage(message)) return;
      if (message.kind === "snapshot" && message.pick !== undefined && copy.state === null) pick = message.pick;
      // A missed message: ask for the whole state again.
      if (receive(copy, message) === "resync") send({ type: "hello" });
    }).then((opened) => {
      if (closed) { opened.close(); return; }
      link = opened;
      send({ type: "hello" });
      // The main window may still be loading: ask until it answers.
      hello = setInterval(() => { if (copy.state) clearInterval(hello); else send({ type: "hello" }); }, 1000);
    });
    // A tab of the browser preview says when it goes; the desktop shell tells the main window itself.
    const leaving = () => { if (isPreview) send({ type: "bye" }); };
    window.addEventListener("pagehide", leaving);
    window.addEventListener("storage", theme);
    return () => { closed = true; clearInterval(hello); link?.close(); window.removeEventListener("pagehide", leaving); window.removeEventListener("storage", theme); };
  });

  $effect(() => {
    const title = windowTitle(copy.state?.planName ?? "");
    document.title = title;
    void titleValidationWindow(title).catch(() => {});
  });

  function attach() {
    send({ type: "attach", pick: view?.pickedIndex() ?? -1 });
    closeSelf();
  }
  function keydown(event: KeyboardEvent) {
    if (!(event.metaKey || event.ctrlKey) || !copy.state) return;
    if (event.key === "Enter") { event.preventDefault(); if (!copy.state.running) send({ type: "start" }); }
    else if (event.key === ".") { event.preventDefault(); if (copy.state.running) send({ type: "stop" }); }
  }
</script>

<svelte:window onkeydown={keydown} />

<div class="window">
  {#if copy.state}
    <ValidationView bind:this={view} state={copy.state} {api} {send} initialPick={pick} onRequestEdit={requestEdit}>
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
