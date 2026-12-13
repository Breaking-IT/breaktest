<script lang="ts">
  let {absolute,onChange}:{absolute:boolean;onChange:(absolute:boolean)=>void}=$props();
</script>

<button type="button" onclick={() => onChange(!absolute)}
  aria-label={absolute ? "Absolute time" : "Relative time"}
  title={absolute ? "Switch to relative time" : "Switch to absolute time"}>
  <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
    <circle cx="8" cy="8" r="6.5"/>
    <path d="M8 4v4l3 1.5"/>
  </svg>
  {absolute ? "Absolute" : "Relative"}
</button>

<style>
  button { font-size:12px; padding:4px 6px; gap:4px; min-width:7em; justify-content:center }
</style>
