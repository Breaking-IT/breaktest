<script lang="ts">
  import { onMount } from "svelte";
  import type { GeneratorSession } from "./generators.svelte";

  let {session, step, name, stop, stopping}: {
    session?:GeneratorSession;
    step:string;
    name:string;
    stop:()=>void;
    stopping:boolean;
  }=$props();
  const steps=$derived(session ? [
    ["scripts","Check and compile scripts"],
    ["data","Prepare test data"],
    ["packages","Build generator packages"],
    ["transfer","Send packages and prepare generators"],
    ["metrics","Wait for the first metric"],
  ] : [
    ["engine","Start the local engine"],
    ["scripts","Check scripts and prepare test data"],
    ["metrics","Wait for the first metric"],
  ]);
  const current=$derived(steps.findIndex(([key])=>key===step));
  let dialog:HTMLDialogElement;
  onMount(()=>{
    dialog.showModal();
    return ()=>dialog.close();
  });
</script>

<dialog bind:this={dialog} aria-labelledby="run-start-title" oncancel={e=>e.preventDefault()}>
  <h2 id="run-start-title">{stopping?"Stopping test":"Starting test"}</h2>
  <div class="dim">{name}</div>
  <ol aria-live="polite">
    {#each steps as [key,label],i}
      <li class:active={i===current} class:done={i<current} aria-current={i===current?"step":undefined}>
        <span class="marker" aria-hidden="true">{i<current?"✓":""}</span>
        {label}
        {#if session && key==="transfer" && session.totalWorkers}
          <small>{session.readyWorkers.length} / {session.totalWorkers} ready</small>
        {/if}
      </li>
    {/each}
  </ol>
  {#if session?.notice}<p role="status">{session.notice}</p>{/if}
  {#if session?.error}<p role="alert">{session.error}</p>{/if}
  <footer><button type="button" disabled={stopping} onclick={stop}>{stopping?"Stopping…":"Stop test"}</button></footer>
</dialog>

<style>
 dialog{color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:12px;width:min(430px,85vw);padding:24px;overflow-wrap:anywhere;box-shadow:0 12px 45px #0003}
 dialog::backdrop{background:#0007}
 h2{margin:0 0 5px;font-size:1.28rem}
 ol{display:grid;gap:16px;list-style:none;padding:20px 0;margin:16px 0;border-block:1px solid var(--line)}
 li{display:flex;gap:12px;align-items:center;color:var(--dim)}
 .marker{box-sizing:border-box;flex:none;width:16px;height:16px;display:grid;place-content:center;border:1px solid var(--line);border-radius:50%}
 .active,.done{color:var(--text)}
 .done .marker{color:var(--ok);background:color-mix(in srgb,var(--ok) 14%,transparent);border:none}
 .active .marker{border:2px solid var(--accent);border-top-color:transparent;animation:rotate .9s linear infinite}
 @keyframes rotate{to{transform:rotate(360deg)}}
 @media (prefers-reduced-motion:reduce){.active .marker{animation:none}}
 small{margin-left:auto;white-space:nowrap;color:var(--dim)}
 footer{display:flex;justify-content:flex-end}
 [role=alert]{color:var(--bad)}
</style>
