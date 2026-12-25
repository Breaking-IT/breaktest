<script module lang="ts">
  import { writable } from "svelte/store";

  const key = "bt-graph-columns";
  const choices = ["auto", "1", "2", "3", "4"];
  const options = choices.map(value => ({value, label:value === "auto" ? "Auto" : value}));
  const saved = localStorage.getItem(key);
  export const graphColumns = writable(saved && choices.includes(saved) ? saved : "auto");

  function choose(value:string) {
    graphColumns.set(value);
    localStorage.setItem(key,value);
  }
</script>

<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
</script>

<label title="Graph columns"><span class="graph-columns-label">Graph columns</span> <Dropdown aria-label="Graph columns" value={$graphColumns} {options} onchange={choose}/></label>

<style>
  label {display:inline-flex;align-items:center;gap:5px;font-size:12px}
</style>
