<script lang="ts">
  import world from "./generator-map/worldLand.json";
  import catalog from "./generator-map/regions.json";
  import { constrain, project, worldView, zoomAt } from "./generator-map/camera.ts";

  let { selected = $bindable("us-east-1") }: { selected?: string } = $props();
  const regions = Object.values(catalog).flat().map(r => ({ ...r, ...project(r) }));
  const current = $derived(regions.find(r => r.id === selected)!);
  let view = $state(worldView);
  let map: HTMLDivElement;
  let drag: { id: number; x: number; y: number; start: typeof view } | undefined;

  function center(point: { x: number; y: number }, zoom = view.zoom) {
    view = constrain(point.x - 450 / zoom, point.y - 187.5 / zoom, zoom);
  }
  function zoom(factor: number) {
    if (view.zoom === 1 && factor > 1) center(current, factor);
    else view = zoomAt(view, factor, { x: .5, y: .5 });
  }
  function wheel(e: WheelEvent) {
    if (map.closest("fieldset:disabled")) return;
    if (!e.deltaY || (view.zoom === 1 && e.deltaY > 0 && !e.ctrlKey)) return;
    e.preventDefault();
    const box = map.getBoundingClientRect();
    view = zoomAt(view, Math.exp(-Math.sign(e.deltaY) * Math.min(.5, Math.abs(e.deltaY) * (e.deltaMode ? .12 : .006))), {
      x: (e.clientX - box.left) / box.width, y: (e.clientY - box.top) / box.height,
    });
  }
  function start(e: PointerEvent) {
    if (view.zoom === 1 || e.button !== 0 || !e.isPrimary || (e.target as Element).closest("button")) return;
    map.setPointerCapture(e.pointerId);
    drag = { id: e.pointerId, x: e.clientX, y: e.clientY, start: view };
  }
  function pan(e: PointerEvent) {
    if (!drag || drag.id !== e.pointerId) return;
    const { start, x, y } = drag;
    view = constrain(start.x + (x - e.clientX) * 900 / map.clientWidth / start.zoom,
      start.y + (y - e.clientY) * 375 / map.clientHeight / start.zoom, start.zoom);
  }
</script>

<div class="region">
  <label for="ec2-region">AWS region</label>
  <select id="ec2-region" value={selected} onchange={e=>{
    selected=e.currentTarget.value;
    center(current);
  }}>
    {#each Object.entries(catalog) as [group, items]}
      <optgroup label={group}>
        {#each items as item}
          <option value={item.id}>{item.name} · {item.id}</option>
        {/each}
      </optgroup>
    {/each}
  </select>
</div>
<div class="map" role="group" aria-label="AWS regions" bind:this={map}
  class:zoomed={view.zoom>1} onwheel={wheel} onpointerdown={start} onpointermove={pan}
  onlostpointercapture={()=>drag=undefined}>
  <svg viewBox={`${view.x} ${view.y} ${900/view.zoom} ${375/view.zoom}`} aria-hidden="true">
    <g transform="scale(.1)" stroke-linejoin="round">
      <path d={world.land} fill="var(--land)" fill-rule="evenodd"/>
      <path d={world.borders} fill="none" stroke="var(--water)" stroke-width={8/view.zoom} opacity=".7"/>
      <path d={world.lakes} fill="var(--water)" fill-rule="evenodd"/>
    </g>
  </svg>
  {#each regions as region (region.id)}
    {@const x=(region.x-view.x)*view.zoom/9}
    {@const y=(region.y-view.y)*view.zoom/3.75}
    {#if x>=0 && x<=100 && y>=0 && y<=100}
      <button type="button" class="pin" aria-pressed={selected===region.id}
        title={region.name+" · "+region.id} aria-label={region.name+" · "+region.id}
        style:left={x+"%"} style:top={y+"%"} onclick={()=>selected=region.id}></button>
    {/if}
  {/each}
</div>
<div class="tools">
  <small>Scroll to zoom · Drag to pan</small>
  <button type="button" disabled={view.zoom===1} onclick={()=>view=worldView}>Reset</button>
  <button type="button" aria-label="Zoom out" disabled={view.zoom===1} onclick={()=>zoom(.5)}>−</button>
  <output aria-label="Map zoom">{Number(view.zoom.toFixed(1))}×</output>
  <button type="button" aria-label="Zoom in" disabled={view.zoom===16} onclick={()=>zoom(2)}>+</button>
</div>

<style>
  .region,.tools { display:flex; align-items:center; gap:6px; flex-wrap:wrap }
  .region { justify-content:space-between; margin-top:8px }
  label { font-weight:600 }
  select { min-width:0; max-width:100%; width:min(73%,320px); height:34px }
  .tools small { color:var(--dim); margin-right:auto }
  .tools button { min-width:30px; height:29px; padding:0 8px }
  output { min-width:3em; text-align:center; font-variant-numeric:tabular-nums }
  .map {
    --land:color-mix(in srgb,var(--accent) 25%,var(--raised));
    --water:var(--bg);
    position:relative; overflow:hidden; border:1px solid var(--line); border-radius:10px;
    background:var(--water); user-select:none;
  }
  .map.zoomed { cursor:grab; touch-action:none }
  .map.zoomed:active { cursor:grabbing }
  svg { width:100%; aspect-ratio:900/375; display:block; pointer-events:none }
  .pin { padding:0; min-width:0; min-height:0; position:absolute; transform:translate(-50%,-50%); width:11px; height:11px; border-radius:50%;
    cursor:pointer; border:1.5px solid var(--water); background:var(--accent) }
  .pin[aria-pressed=true] { z-index:1; background:var(--ok); box-shadow:0 0 0 4px color-mix(in srgb,var(--ok) 32%,transparent) }
  .pin:hover, .pin:focus-visible { z-index:2; border-color:var(--text); box-shadow:0 0 0 3px var(--select) }
</style>
