<script lang="ts">
  import world from "./generator-map/worldLand.json";
  import catalog from "./generator-map/regions.json";

  const groups = Object.entries(catalog);
  const regions = Object.values(catalog).flat();
  let selected = $state(regions[0].id);
  // Same modified Kavrayskiy VII projection as Cloud's offline map.
  function project(lon: number, lat: number) {
    return {
      x: 450 + 2.49 * lon * Math.sqrt(1 - 3 * (lat / 180) ** 2),
      y: (87 - lat) * 2.55,
    };
  }
</script>

<div class="heading">
  <h3>Cloud load generators</h3>
  <span>Coming soon</span>
</div>
<p>Explore sample AWS regions. Provisioning and billing are disabled in this preview.</p>
<div class="map">
  <svg viewBox="0 0 900 375" aria-hidden="true">
    <g transform="scale(.1)" stroke-linejoin="round">
      <path d={world.land} fill="var(--land)" fill-rule="evenodd"/>
      <path d={world.borders} fill="none" stroke="var(--water)" stroke-width="8" opacity=".65"/>
      <path d={world.lakes} fill="var(--water)" fill-rule="evenodd"/>
    </g>
  </svg>
  {#each regions as region (region.id)}
    {@const point = project(region.lon, region.lat)}
    <button type="button" class="pin" aria-pressed={selected === region.id}
      title={region.name+" · "+region.id} aria-label={region.name+" · "+region.id}
      style:left={point.x/9+"%"} style:top={point.y/3.75+"%"}
      onclick={() => selected=region.id}></button>
  {/each}
</div>
<label>
  AWS region
  <select bind:value={selected}>
    {#each groups as [group, items]}
      <optgroup label={group}>
        {#each items as item}
          <option value={item.id}>{item.name} · {item.id}</option>
        {/each}
      </optgroup>
    {/each}
  </select>
</label>
<div class="options">
  <div>
    <strong>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 18H6a5 5 0 0 1-.7-10A7 7 0 0 1 19 9a4.5 4.5 0 0 1 0 9h-2M12 21V10m-4 4 4-4 4 4"/></svg>
      Your AWS account
    </strong>
    <p>Launch the BreakTest AMI from AWS Marketplace in your own account. AWS handles billing.</p>
  </div>
  <div>
    <strong>
      <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h1M7 16.5h1"/></svg>
      BreakTest managed
    </strong>
    <p>Buy prepaid credits through Stripe. Each launch requires enough credits in your BreakTest budget.</p>
  </div>
</div>

<style>
  .heading, strong, label { display:flex; align-items:center; gap:9px }
  h3 { margin:0; font-size:1.13em }
  .heading span { font-size:11px; font-weight:600; color:var(--accent); background:var(--select); padding:3px 8px; border-radius:12px }
  p { color:var(--dim); margin:5px 0 0 }
  .map {
    --land:color-mix(in srgb,var(--accent) 25%,var(--raised));
    --water:var(--bg);
    position:relative; border:1px solid var(--line); border-radius:10px; margin:14px 0 10px;
    background:radial-gradient(ellipse at 50% 40%,color-mix(in srgb,var(--accent) 8%,var(--water)),var(--water) 75%);
  }
  .map svg { width:100%; display:block }
  .pin { padding:0; position:absolute; transform:translate(-50%,-50%); width:10px; height:10px; border-radius:50%;
    border:1.5px solid var(--water); background:var(--accent) }
  .pin:hover, .pin:focus-visible { z-index:2; border-color:var(--text); box-shadow:0 0 0 3px var(--select) }
  .pin[aria-pressed=true] { z-index:1; background:var(--ok); box-shadow:0 0 0 4px color-mix(in srgb,var(--ok) 32%,transparent) }
  label { justify-content:space-between; font-weight:600 }
  select { font-weight:400; max-width:72% }
  .options { display:grid; grid-template-columns:repeat(auto-fit,minmax(min(224px,100%),1fr)); gap:10px; margin-top:16px }
  .options div { border:1px solid var(--line); background:var(--raised); border-radius:9px; padding:14px }
  strong svg { flex:none; width:19px; height:19px; stroke:var(--accent); stroke-width:1.8; fill:none; stroke-linecap:round; stroke-linejoin:round }
</style>
