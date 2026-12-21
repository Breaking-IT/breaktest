<script lang="ts">
  import type { Generator } from "./generators.svelte";
  let { items, live=false, expanded=live }:{items:Generator[];live?:boolean;expanded?:boolean}=$props();
  let selected=$state("");
  const locations=$derived([...new Set(items.map(g=>g.location).filter(Boolean))]);
  const rows=$derived(items.filter(g=>!selected||selected==="id:"+g.id||selected==="location:"+g.location));
</script>
<details open={expanded}>
  <summary>Load generators · {items.length}{items.some(g=>g.lost)?" · Degraded":""}</summary>
  <select aria-label="Filter generator statistics" bind:value={selected}>
    <option value="">All generators</option>
    {#each locations as location}<option value={"location:"+location}>Location · {location}</option>{/each}
    {#each items as g}<option value={"id:"+g.id}>Generator · {g.id}</option>{/each}
  </select>
  <table>
    <thead><tr><th>Generator</th><th>Location</th>{#if live}<th>Users</th>{/if}<th>Requests</th><th>Errors</th></tr></thead>
    <tbody>{#each rows as g}<tr><td>{g.id}{g.lost?" (lost)":""}</td><td>{g.location||"—"}</td>{#if live}<td>{g.users??0}</td>{/if}<td>{g.requests??0}</td><td>{g.errors??0}</td></tr>{/each}</tbody>
    <tfoot><tr><th colspan="2">Selected total</th>{#if live}<th>{rows.reduce((n,g)=>n+(g.users??0),0)}</th>{/if}<th>{rows.reduce((n,g)=>n+(g.requests??0),0)}</th><th>{rows.reduce((n,g)=>n+(g.errors??0),0)}</th></tr></tfoot>
  </table>
</details>
<style>
  details{padding:10px 0;max-height:300px;overflow:auto;flex:none}summary{cursor:pointer;font-weight:600}select{margin:8px 0}table{width:100%;text-align:left;font-variant-numeric:tabular-nums}td,th{padding:4px 8px}tfoot th{border-top:1px solid var(--line)}
</style>
