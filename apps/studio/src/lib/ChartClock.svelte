<script lang="ts">
  let {absolute,onChange}:{absolute:boolean;onChange:(absolute:boolean)=>void}=$props();
</script>
<label>Time <select aria-label="Time axis" value={absolute?"absolute":"relative"} onchange={e=>onChange(e.currentTarget.value==="absolute")}><option value="relative">Relative</option><option value="absolute">Absolute</option></select></label>
<style>label{display:inline-flex;align-items:center;gap:5px;font-size:12px}</style>
