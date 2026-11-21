<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  let {absolute,onChange}:{absolute:boolean;onChange:(absolute:boolean)=>void}=$props();
</script>
<label>Time <Dropdown aria-label="Time axis" value={absolute?"absolute":"relative"} onchange={v=>onChange(v==="absolute")} options={[{value:"relative",label:"Relative"},{value:"absolute",label:"Absolute"}]} /></label>
<style>label{display:inline-flex;align-items:center;gap:5px;font-size:12px}</style>
