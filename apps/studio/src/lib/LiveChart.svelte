<script lang="ts">
  import ChartClock from "./ChartClock.svelte";
  import { untrack } from "svelte";
  import { formatChartMetric, niceStep, type Series, type Unit } from "./live-chart";
  import {dragTime,timeAxis,timeLabel,type TimeRange} from "./chart-time";
  let {title,times,series,legendSeries,startMs,timingDecimals,absolute,onTimeChange,zoom,anyZoom,onZoom,onZoomAll,onReset}:{
    title:string; times:number[]; series:Series[]; startMs:number;timingDecimals:number;absolute:boolean;onTimeChange:(v:boolean)=>void;
    legendSeries?: Series[];
    zoom:TimeRange|null;anyZoom:boolean;onZoom:(r:TimeRange)=>void;onZoomAll:(r:TimeRange)=>void;onReset:()=>void;
  }=$props();
  const clip=$props.id();
  function doubleClick(event:MouseEvent){
    if((event.target as Element).closest("button,table,label,select"))return;
    pointer=null;
    if(anyZoom)onReset();else if(expanded)closeLarge();else expanded=true;
  }
  let selected = $state<string[] | null>(null);
  const visible = (name:string) => selected === null || selected.includes(name);
  function select(name:string, toggle:boolean) {
    if (!toggle) { selected=[name]; return; }
    const current=selected ?? series.map(s=>s.name);
    const next=current.includes(name) ? current.filter(n=>n!==name) : [...current,name];
    selected=series.every(s=>next.includes(s.name)) ? null : next;
  }
  let expanded = $state(false);
  let card:HTMLElement;
  let expandButton:HTMLButtonElement;
  function openLarge(el:HTMLDialogElement) { el.showModal(); }
  function closeLarge() { expanded=false; requestAnimationFrame(()=>expandButton?.focus()); }
  function shortcut(event:KeyboardEvent) {
    if(event.key.toLowerCase()!=="v" || event.repeat || event.metaKey || event.ctrlKey || event.altKey) return;
    if (event.target instanceof Element && event.target.closest("input,textarea,[contenteditable=true]")) return;
    if (expanded) { event.preventDefault(); closeLarge(); }
    else if (!document.querySelector("dialog[open]") && (card?.matches(":hover") || (!document.querySelector("figure:hover") && card?.contains(document.activeElement)))) {
      event.preventDefault(); expanded=true;
    }
  }
  const colors = ["#4b9fea", "#e29b38", "#41ae86", "#bc83e4", "#da727d", "#48adb8", "#b7aa54"];
  let plotWidth = $state(580), plotHeight = $state(184);
  const width = $derived(plotWidth || 580), height = $derived(plotHeight || 184);
  const top = 12, labelInset = 8, tickGap = 5;
  const bottom = $derived(height - 24);
  const axisMidpoint = $derived((top + bottom) / 2);
  // SVG units match CSS pixels. Tick text, marker size and spacing stay fixed when enlarged.
  const labelWidth = (label: string) => [...label].length * 7;
  let progress = $state(1);
  const latest = $derived(times.at(-1) ?? 0);
  let origin = $state(0);
  let initialValues = $state.raw(new Map<string,number | null | undefined>());
  let previousSample: { time:number; values:Map<string,number | null | undefined> } | undefined;
  $effect(() => {
    const sample = { time: latest, values: new Map(series.map(s => [s.name,s.values.at(-1)])) };
    const prior = previousSample;
    previousSample = sample;
    if (!prior || prior.time >= sample.time || !prior.time || times.length < 2 || matchMedia("(prefers-reduced-motion: reduce)").matches) {
      progress = 1; origin = latest; return;
    }
    const fraction = untrack(()=>progress);
    const oldValues = untrack(()=>initialValues);
    initialValues = new Map([...prior.values].map(([key,last])=>{
      const first=oldValues.get(key);
      return [key, last==null || first==null ? last : first+(last-first)*fraction];
    }));
    origin = untrack(()=>origin)+(prior.time-untrack(()=>origin))*fraction;
    const start = performance.now();
    let frame = 0;
    progress = 0;
    function animate(now: number) {
      progress = Math.min(1, (now - start) / 1000);
      if (progress < 1) frame = requestAnimationFrame(animate);
    }
    frame = requestAnimationFrame(animate);
    return () => cancelAnimationFrame(frame);
  });
  const end = $derived((origin + (latest - origin) * progress) || 1);
  function endpoint(s: Series) {
    const last = s.values.at(-1), before = initialValues.get(s.name);
    return last == null || before == null ? last : before + (last - before) * progress;
  }
  const range=$derived<TimeRange>(zoom ?? [0,end]);
  const ticks=$derived(timeAxis(range,startMs,absolute));
  const units = $derived([...new Set(series.map(s => s.unit))]);
  const showMin = $derived(units.includes("ms"));
  const showAvg = $derived(!units.includes("VU"));
  const showTotal = $derived(units.includes("errors"));
  const peak = (s: Series) => s.values.reduce<number | null>((m,v) => v === null ? m : Math.max(m ?? v, v), null);
  const legendByName = $derived(legendSeries ? new Map(legendSeries.map(s => [s.name, s])) : null);
  const rows = $derived(series.map((s,i) => ({
    ...s, color: s.color ?? (s.unit==="errors" ? "#e35f61" : colors[i % colors.length]), last: s.values.at(-1),
    peak: peak(s),
  })));
  const legend = $derived(rows.map(row => {
    const s = legendByName ? legendByName.get(row.name) : row;
    const sum = s?.values.reduce<number>((total, v) => total + (v ?? 0), 0) ?? 0;
    return { ...row, min: s?.min,
      mean: s && (s.avg !== undefined ? s.avg : sum / Math.max(1, s.values.length)),
      max: s && (s.max !== undefined ? s.max : s === row ? row.peak : peak(s)),
      total: row.unit === "errors" ? sum : null,
    };
  }));
  const plotRows=$derived([...rows.filter(r=>r.unit==="errors"),...rows.filter(r=>r.unit!=="errors")]);
  const scales = $derived.by(() => {
    const result = new Map<Unit, number>();
    for (const u of units) {
      const max = rows.reduce((m,r) => r.unit === u && visible(r.name) ? Math.max(m,r.peak ?? 0) : m, 0);
      const minStep = u === "ms" ? 10 ** -timingDecimals : u === "RPS" ? 0.1 : u === "VU" || u === "errors" ? 1 : 0;
      result.set(u, Math.max(minStep, niceStep(max / 4)));
    }
    return result;
  });
  const metric = (value:number|null|undefined, unit:Unit) => formatChartMetric(value, unit, timingDecimals);
  const axes = $derived(units.map(unit => {
    const values = [0, 1, 2, 3, 4].map(n => {
      const value = n * scales.get(unit)!;
      return { value, label: metric(value, unit) };
    });
    const gutter = 2 * labelInset + 2 * tickGap + Math.max(...values.map(tick => labelWidth(tick.label)));
    return { unit, values, gutter };
  }));
  const left = $derived(axes[0]?.gutter ?? labelInset);
  const right = $derived(width - (axes[1]?.gutter ?? labelInset));
  const x = (t:number) => left + (right-left)*(t-range[0])/(range[1]-range[0]);
  const y = (v:number,u:Unit) => bottom - (bottom-top)*v/(4*scales.get(u)!);
  let pointer = $state<{x:number;y:number;cx:number;cy:number}|null>(null);
  function hover(event:PointerEvent) {
    const transform=(event.currentTarget as SVGSVGElement).getScreenCTM();
    if(!transform) return;
    const p=new DOMPoint(event.clientX,event.clientY).matrixTransform(transform.inverse());
    pointer=p.x>=left && p.x<=right && p.y>=top && p.y<=bottom ? {x:p.x,y:p.y,cx:event.clientX,cy:event.clientY} : null;
  }
  const hovered = $derived.by(()=>{
    if(!pointer || !times.length) return null;
    const px=pointer.x, py=pointer.y;
    const timeAt=(i:number)=>i===times.length-1 ? end : times[i];
    let lo=0,hi=times.length-1;
    while(lo<hi){const mid=(lo+hi)>>1;if(x(timeAt(mid))<px)lo=mid+1;else hi=mid;}
    const i=lo && px-x(timeAt(lo-1))<x(timeAt(lo))-px ? lo-1 : lo;
    const ranked=rows.filter(r=>visible(r.name)).flatMap(r=>{
      const value=i===times.length-1 ? endpoint(r) : r.values[i];
      return value==null ? [] : [{name:r.name, value, unit:r.unit, color:r.color, distance:Math.abs(y(value,r.unit)-py)}];
    }).sort((a,b)=>b.value-a.value);
    if(!ranked.length) return null;
    const closest=ranked.reduce((a,b)=>a.distance<=b.distance?a:b);
    const shown=ranked.slice(0,10);
    if(!shown.includes(closest)) shown.push(closest);
    return {shown,closest,at:timeAt(i),left:px>(left+right)/2};
  });
  let tipWidth=$state(0),tipHeight=$state(0);
  function showTip(el:HTMLElement){el.showPopover();}
  function path(s:Series) {
    let start = true, d = "";
    s.values.forEach((v,i) => {
      if (v === null) { start = true; return; }
      d += (start ? "M" : "L") + x(i === times.length-1 ? end : times[i]).toFixed(2) + " " + y(i === times.length-1 ? endpoint(s) ?? v : v,s.unit).toFixed(2);
      if (start) d += "h0";
      start = false;
    });
    return d;
  }
</script>

<svelte:window onkeydown={shortcut} />
{#snippet chart()}
  <!-- svelte-ignore a11y_figcaption_parent (both render sites are figure elements) -->
  <figcaption><span>{title}</span>{#if expanded}<ChartClock {absolute} onChange={onTimeChange}/>{/if}{#if zoom}<button class="zoom-all" onclick={()=>onZoomAll(zoom!)} title="Apply this time range to all graphs">Zoom All</button>{/if}<button class="expand" bind:this={expandButton} aria-label={(expanded?"Close ":"Enlarge ")+title} title="Double-click or press V" onclick={()=>expanded ? closeLarge() : expanded=true}>{expanded?"Close":"⛶"}</button></figcaption>
  {#if times.length && rows.length}
    <div class="plot" bind:clientWidth={plotWidth} bind:clientHeight={plotHeight}><svg use:dragTime={{left,right,top,bottom,range,select:onZoom}} onpointermove={hover} onpointerleave={()=>pointer=null} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={title + " by elapsed time"}>
      {#each axes as {unit, values},i}
        {@const labelX = i ? width - labelInset : labelInset}
        <text x={labelX} y={axisMidpoint} transform={`rotate(${i ? 90 : -90} ${labelX} ${axisMidpoint})`} text-anchor="middle" dominant-baseline="central">{unit}</text>
        {#each values as {value, label}}
          {#if !i}<line x1={left} x2={right} y1={y(value,unit)} y2={y(value,unit)}/>{/if}
          <text x={i ? right + tickGap : left - tickGap} y={y(value,unit)+3} text-anchor={i ? "start" : "end"}>{label}</text>
        {/each}
      {/each}
      {#each ticks as t}
        {@const half = labelWidth(t.label) / 2}
        <text x={Math.max(half, Math.min(width - half, x(t.seconds)))} y={bottom + 17} text-anchor="middle">{t.label}</text>
      {/each}
      <defs><clipPath id={clip}><rect x={left} y={top-2} width={right-left} height={bottom-top+4}/></clipPath></defs>
      <g clip-path={"url(#"+clip+")"}>
      {#each plotRows as row (row.name)}
        {#if visible(row.name)}
          {#if row.unit==="errors"}
            {#each row.values as value,i}
              {@const to=x(i===times.length-1 ? end : times[i])}
              {@const from=x(i ? times[i-1] : 0)}
              {#if value!=null && value>0}<rect x={from+0.5} y={y(value,row.unit)} width={Math.max(.6,to-from-1)} height={bottom-y(value,row.unit)} fill={row.color}/>{/if}
            {/each}
          {:else}
          <path d={path(row)} fill="none" stroke={row.color} stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linecap="round"/>
          {#if row.last != null}<circle cx={x(end)} cy={y(endpoint(row)!,row.unit)} r="2.8" fill={row.color}/>{/if}
          {/if}
        {/if}
      {/each}
      {#if hovered}<line x1={x(hovered.at)} x2={x(hovered.at)} y1={top} y2={bottom} stroke-dasharray="3 3"/>{/if}
      </g>
    </svg>
    {#if hovered && pointer}<aside popover="manual" use:showTip bind:offsetWidth={tipWidth} bind:offsetHeight={tipHeight}
      style:left={Math.max(4,Math.min(pointer.cx+12,innerWidth-tipWidth-6))+"px"}
      style:top={(pointer.cy+tipHeight+18<innerHeight ? pointer.cy+14 : Math.max(4,pointer.cy-tipHeight-12))+"px"}>
      <small>{timeLabel(hovered.at,startMs,absolute)}</small>
      {#each hovered.shown as item}<div class:closest={item===hovered.closest}><span>{item.name}</span><span>{metric(item.value,item.unit)} {item.unit}</span></div>{/each}
    </aside>{/if}</div>
    <div class="legend"><table><thead><tr><th>Series</th>{#if showMin}<th>Min{units.length===1 ? " ("+units[0]+")" : ""}</th>{/if}{#if showAvg}<th>Avg{units.length===1 ? " ("+units[0]+")" : ""}</th>{/if}<th>Max{units.length===1 ? " ("+units[0]+")" : ""}</th>{#if showTotal}<th>Total</th>{/if}</tr></thead><tbody>
      {#each legend as row (row.name)}
        <!-- svelte-ignore a11y_click_events_have_key_events (the series button handles keyboard activation) -->
        <tr ondblclick={()=>selected=null} class:muted={!visible(row.name)} onclick={e=>select(row.name,e.shiftKey)}>
          <td><button class="series" aria-pressed={visible(row.name)} title={row.name+" · Click to isolate. Shift-click to toggle. Double-click to show all."} aria-label={row.name} onkeydown={e=>{
            if(e.shiftKey && (e.key==="Enter" || e.key===" ")) { e.preventDefault();select(row.name,true); }
          }}><i style:background={row.color}></i><span class="metric-label">{row.name}</span>{#if units.length>1}<small>({row.unit})</small>{/if}</button></td>
          {#if showMin}<td>{row.unit === "errors" ? "" : metric(row.min,row.unit)}</td>{/if}
          {#if showAvg}<td>{row.unit === "errors" ? "" : metric(row.mean,row.unit)}</td>{/if}
          <td>{row.unit === "errors" ? "" : metric(row.max,row.unit)}</td>
          {#if showTotal}<td>{row.unit === "errors" ? metric(row.total,row.unit) : ""}</td>{/if}
        </tr>
      {/each}
    </tbody></table></div>
  {:else}<p class="dim">Waiting for samples…</p>{/if}
{/snippet}
<figure bind:this={card} ondblclick={doubleClick}>
  {#if !expanded}{@render chart()}{/if}
</figure>
{#if expanded}
  <dialog aria-label={title} use:openLarge oncancel={closeLarge}><figure ondblclick={doubleClick}>{@render chart()}</figure></dialog>
{/if}
<style>
  .plot{position:relative;aspect-ratio:580/184;min-height:126px}
  aside{position:fixed;inset:auto;margin:0;pointer-events:none;max-width:min(480px,85vw);padding:6px 9px;background:color-mix(in srgb,var(--panel) 88%,transparent);color:var(--text);border:1px solid var(--line);border-radius:5px;font-size:11px}
  aside div{display:flex;justify-content:space-between;gap:12px}aside div span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}aside div span:last-child{white-space:nowrap;font-variant-numeric:tabular-nums}aside .closest{font-weight:750;color:var(--accent)}
  figcaption{display:flex;justify-content:space-between;align-items:center}
  figcaption{gap:6px}figcaption>span{margin-right:auto}.zoom-all{margin-right:5px}
  .expand{padding:2px 6px;background:transparent;color:var(--dim)}
  dialog{width:min(92vw,1600px);max-height:92vh;padding:0;background:var(--bg);color:var(--text);border:1px solid var(--line);border-radius:8px}
  dialog::backdrop{background:#0008}
  dialog .plot{aspect-ratio:auto;height:min(65vh, 550px)}
  dialog .legend{max-height:24vh}
  tr.muted{opacity:.5}
  tbody tr{cursor:pointer;user-select:none}

  figure{margin:0;min-width:0;border:1px solid var(--line);border-radius:6px;padding:10px;background:var(--bg)}
  figcaption{font-weight:600;font-size:12px}svg{touch-action:none;user-select:none;width:100%;height:100%;display:block}svg text{fill:var(--dim);font:11px var(--mono)}line{stroke:var(--line);vector-effect:non-scaling-stroke}
  .legend{max-height:150px;overflow:auto}table{width:100%;border-collapse:collapse;font-size:11px}td,th{text-align:right;padding:1px 5px;line-height:1.2;font-variant-numeric:tabular-nums}th{color:var(--dim);position:sticky;top:0;z-index:1;background:var(--raised)}td:not(:first-child){font-family:var(--mono)}td:not(:first-child),th:not(:first-child){width:1%;min-width:5ch;white-space:nowrap}td:first-child,th:first-child{text-align:left;width:100%;max-width:0}
  .metric-label{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.series small{flex:none}
  .series{max-width:100%;min-height:0;padding:0;line-height:1.2;font:inherit;background:transparent;border:0;color:inherit;display:flex;align-items:center;gap:5px}.series[aria-pressed="true"]{color:var(--accent)}i{width:12px;height:3px;flex:none}
</style>
