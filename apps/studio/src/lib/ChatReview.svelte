<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import DiffView from "./DiffView.svelte";
  import { reviewDiff, type FileReview } from "./chat-review";

  let { path, chatId, turnId, files, close }: {
    path:string; chatId:string; turnId:string; files:string[]; close:()=>void;
  } = $props();

  let dialog: HTMLDialogElement;
  let index = $state(0);
  let split = $state(false);
  onMount(() => {
    index = Math.max(0, files.findIndex(file => /\.[cm]?[jt]sx?$/i.test(file)));
    dialog.showModal();
  });
  const review = $derived(invoke<FileReview>("agent_file_review", {path, chat:chatId, turnId, index}).then(reviewDiff));
</script>

<dialog bind:this={dialog} onclose={close} aria-label="Changes in this turn">
  <header>
    <strong>Changes in this turn</strong>
    <span>{files.length} {files.length === 1 ? 'file' : 'files'}</span>
    <button class="ghost" aria-pressed={split} onclick={()=>split=!split}>Side by side</button>
    <button onclick={()=>dialog.close()}>Close</button>
  </header>
  <div class="review">
    <nav aria-label="Changed files">
      {#each files as file, i}
        <button class="ghost" aria-current={index===i ? 'true' : undefined} onclick={()=>index=i}>{file}</button>
      {/each}
    </nav>
    {#key index}
      <section>
        {#await review}
          <p>Loading changes…</p>
        {:then result}
          <div class="summary">
            <strong>{files[index]}</strong>
            <span>{result.change}</span>
            <b class="added" aria-label="{result.added} lines added">+{result.added}</b>
            <b class="removed" aria-label="{result.removed} lines removed">−{result.removed}</b>
          </div>
          {#each result.notes as note}<p>{note}</p>{/each}
          <DiffView lines={result.diff} layout={split ? 'split' : 'unified'} left="Before" right="After" label={"Changes to "+files[index]} />
        {:catch error}
          <p role="alert">{String(error)}</p>
        {/await}
      </section>
    {/key}
  </div>
</dialog>

<style>
  dialog{width:min(1100px,94vw);height:min(780px,84vh);padding:0;box-sizing:border-box;border:1px solid var(--line);border-radius:12px;background:var(--panel);color:var(--text);font-size:13px}
  dialog[open]{display:flex;flex-direction:column}
  dialog::backdrop{background:#0007}
  header,.summary{display:flex;align-items:center;gap:10px;padding:12px 16px;flex-wrap:wrap}
  header{border-bottom:1px solid var(--line)}
  header span{margin-right:auto}
  span,p{color:var(--dim);font-size:12px}
  button{font-size:12px}
  button[aria-current],button[aria-pressed=true]{color:var(--accent);background:var(--select)}
  .review{display:grid;grid-template-columns:minmax(160px,24%) minmax(0,1fr);min-height:0;flex:1}
  nav,section{overflow:auto;min-height:0}
  nav{padding:8px;border-right:1px solid var(--line)}
  nav button{display:block;width:100%;text-align:left;padding:7px;overflow-wrap:anywhere}
  section{padding:0 12px 12px}
  .summary{position:sticky;top:0;padding:12px 0;background:var(--panel);z-index:1}
  .summary strong{font-family:var(--mono);overflow-wrap:anywhere;margin-right:auto}
  .added{color:var(--ok)}
  .removed{color:var(--bad)}
  @media(max-width:680px){
    .review{display:flex;flex-direction:column}
    nav{display:flex;max-height:90px;flex:none;border-bottom:1px solid var(--line)}
    nav button{white-space:nowrap;width:auto}
  }
</style>
