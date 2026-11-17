<script lang="ts">
  import { niceStep, timeStep, type Series, type Unit } from "./live-chart";
  import { formatDuration } from "./load-model";
  let { title, times, series }: { title: string; times: number[]; series: Series[] } = $props();
  let hidden = $state<string[]>([]);
  const colors = ["#4b9fea", "#e29b38", "#41ae86", "#bc83e4", "#da727d", "#48adb8", "#b7aa54"];
  const left = 55, right = 520, top = 24, bottom = 158;
  const end = $derived(times.at(-1) || 1);
  const step = $derived(timeStep(end));
  const ticks = $derived(Array.from({length: Math.floor(end / step) + 1}, (_, i) => i * step));
  const units = $derived([...new Set(series.map(s => s.unit))]);
  const rows = $derived(series.map((s,i) => ({
    ...s, color: colors[i % colors.length], last: s.values.at(-1),
    peak: s.values.reduce<number | null>((m,v) => v === null ? m : Math.max(m ?? v, v), null),
  })));
  const scales = $derived.by(() => {
    const result = new Map<Unit, number>();
    for (const u of units) {
      const max = rows.reduce((m,r) => r.unit === u && !hidden.includes(r.name) ? Math.max(m,r.peak ?? 0) : m, 0);
      result.set(u, Math.max(u === "VU" ? 1 : 0, niceStep(max / 4)));
    }
    return result;
  });
  const x = (t:number) => left + (right-left)*t/end;
  const y = (v:number,u:Unit) => bottom - (bottom-top)*v/(4*scales.get(u)!);
  const number = (v:number | null | undefined) => v == null ? "—" : v.toLocaleString(undefined, { maximumFractionDigits: 2 });
  function path(s:Series) {
    let start = true, d = "";
    s.values.forEach((v,i) => {
      if (v === null) { start = true; return; }
      d += (start ? "M" : "L") + x(times[i]).toFixed(2) + " " + y(v,s.unit).toFixed(2);
      if (start) d += "h0";
      start = false;
    });
    return d;
  }
</script>

<figure>
  <figcaption>{title}</figcaption>
  {#if times.length && rows.length}
    <svg viewBox="0 0 580 184" role="img" aria-label={title + " by elapsed time"}>
      {#each units as unit,i}
        <text x={i ? right : left} y="13" text-anchor={i ? "end" : "start"}>{unit}</text>
        {#each [0,1,2,3,4] as n}
          {@const value = n * scales.get(unit)!}
          {#if !i}<line x1={left} x2={right} y1={y(value,unit)} y2={y(value,unit)}/>{/if}
          <text x={i ? right+5 : left-5} y={y(value,unit)+3} text-anchor={i ? "start" : "end"}>{number(value)}</text>
        {/each}
      {/each}
      {#each ticks as t}<text x={x(t)} y="177" text-anchor="middle">{formatDuration(t) || "0s"}</text>{/each}
      {#each rows as row (row.name)}
        {#if !hidden.includes(row.name)}
          <path d={path(row)} fill="none" stroke={row.color} stroke-width="2" stroke-linecap="round"/>
          {#if row.last != null}<circle cx={right} cy={y(row.last,row.unit)} r="2.8" fill={row.color}/>{/if}
        {/if}
      {/each}
    </svg>
    <div class="legend"><table><thead><tr><th>Series</th><th>Latest</th><th>Peak</th></tr></thead><tbody>
      {#each rows as row (row.name)}<tr><td><label><input type="checkbox" checked={!hidden.includes(row.name)} onchange={() => hidden = hidden.includes(row.name) ? hidden.filter(n => n !== row.name) : [...hidden,row.name]}/><i style:background={row.color}></i>{row.name}</label></td><td>{number(row.last)} {row.unit}</td><td>{number(row.peak)} {row.unit}</td></tr>{/each}
    </tbody></table></div>
  {:else}<p class="dim">Waiting for samples…</p>{/if}
</figure>
<style>
  figure{margin:0;min-width:0;border:1px solid var(--line);border-radius:6px;padding:10px;background:var(--bg)}
  figcaption{font-weight:600;font-size:12px}svg{width:100%;display:block}svg text{fill:var(--dim);font:11px var(--mono)}line{stroke:var(--line)}
  .legend{max-height:150px;overflow:auto}table{width:100%;border-collapse:collapse;font-size:11px}td,th{text-align:right;padding:3px 5px;font-variant-numeric:tabular-nums}th{color:var(--dim)}td:first-child,th:first-child{text-align:left}label{display:flex;align-items:center;gap:5px}i{width:12px;height:3px;flex:none}
</style>
