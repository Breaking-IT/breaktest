<script lang="ts">
  import { untrack } from "svelte";
  import { ChartScale } from "./chart-scale";
  import ChartClock from "./ChartClock.svelte";
  import {formatChartMetric, niceStep} from "./live-chart";
  import type {RawPoint} from "./backend";
  import {dragTime,liveTickEnd,timeAxis,timeLabel,type TimeRange} from "./chart-time";
  let {running,emptyMessage,endSeconds,name,points,total,onClose,startMs,timingDecimals,absolute,onTimeChange,zoom,onZoom,onZoomAll,onReset,score=false,loading=false}:{
    /** The points hold a score times 1000 (CLS): shown as the score. */
    score?:boolean;
    /** The samples of the period shown are still being read: those shown are of the one before. */
    loading?:boolean;
    emptyMessage?:string;endSeconds?:number;running:boolean;name:string;points:RawPoint[];total:number;onClose:()=>void;startMs:number;timingDecimals:number;absolute:boolean;onTimeChange:(v:boolean)=>void;
    zoom:TimeRange|null;onZoom:(r:TimeRange)=>void;onZoomAll:(r:TimeRange)=>void;onReset:()=>void;
  }=$props();
  const end=$derived(Math.max(running ? 0.025 : 1, endSeconds ?? 0, ((points.at(-1)?.[0] ?? startMs)-startMs)/1000));
  const range=$derived<TimeRange>(zoom ?? [0,end]);
  // Tick labels and nearest-sample lookup need at most one refresh per second.
  const axisEnd=$derived(running ? liveTickEnd(end) : end);
  const ticks=$derived(timeAxis(zoom ?? [0,axisEnd],startMs,absolute));
  const x=(s:number)=>65+640*(s-range[0])/(range[1]-range[0]);
  const step=$derived(Math.max(10 ** -timingDecimals, niceStep(points.reduce((v,p)=>Math.max(v,p[1]/1000),0)/4)));
  const clip = $props.id();
  const scale = new ChartScale();
  $effect.pre(() => scale.update(step,0,points.length > 0));
  let yZoom = $state<TimeRange|null>(null);
  const yRange = $derived<TimeRange>(yZoom ?? [0,4000*scale.current.step]);
  const pixelsPerUs = $derived(220/(yRange[1]-yRange[0]));
  const y = (us:number) => 252 - (us-yRange[0])*pixelsPerUs;
  const yTicks = $derived.by(() => {
    if (!yZoom) return scale.current.ticks;
    const step=niceStep((yZoom[1]-yZoom[0])/4000);
    const result=[];
    for(let n=Math.ceil(yZoom[0]/1000/step); n*step<=yZoom[1]/1000; n++) result.push({value:n*step,opacity:1});
    return result;
  });
  function reset(){yZoom=null;onReset();}
  let pointer = $state.raw<DOMPoint | null>(null);
  function hover(event:PointerEvent) {
    const transform = (event.currentTarget as SVGSVGElement).getScreenCTM();
    if (event.buttons || !transform || event.pointerType === "touch") { pointer=null; return; }
    const p = new DOMPoint(event.clientX,event.clientY).matrixTransform(transform.inverse());
    pointer = p.x >= 65 && p.x <= 705 && p.y >= 32 && p.y <= 252 ? p : null;
  }
  const nearest = $derived.by(() => {
    if (!pointer) return null;
    const [lo, hi] = zoom ?? [0, Math.min(axisEnd, untrack(() => end))];
    const from = startMs + lo*1000, to = startMs + hi*1000;
    const scaleX = 640/(to-from), scaleY = untrack(() => pixelsPerUs);
    const px = pointer.x-65, py = 252-pointer.y;
    const [bottom,top]=yRange;
    let best: RawPoint | null = null, distance = Infinity;
    for (const sample of points) {
      if (sample[0] < from || sample[0] > to || sample[1] < bottom || sample[1] > top) continue;
      const dx = (sample[0]-from)*scaleX - px, dy = (sample[1]-bottom)*scaleY - py;
      const d = dx*dx + dy*dy;
      if (d < distance) { best = sample; distance = d; }
    }
    if (!best) return null;
    const seconds = (best[0] - startMs) / 1000;
    return {seconds, us:best[1], time:timeLabel(seconds,startMs,absolute), ms:score ? (best[1]/1e6).toFixed(3) : formatChartMetric(best[1]/1000,"ms",timingDecimals)+" ms", ok:best[2] !== false};
  });
  // Build the marker paths on the tick range so advancing the live clock only scales the layer.
  const dotRange = $derived<TimeRange>(zoom ?? [0, axisEnd]);
  const dotSpan = $derived(Math.max(0.025, dotRange[1] - dotRange[0]));
  const dots=$derived.by(()=>{
    const paths={ok:"",error:""};
    for(const [at,us,ok] of points){
      const seconds=(at-startMs)/1000;
      if(zoom && (seconds<zoom[0] || seconds>zoom[1]))continue;
      if(yZoom && (us < yZoom[0] || us > yZoom[1])) continue;
      const cx = 640 * (seconds - dotRange[0]) / dotSpan;
      // A nonzero segment with round caps stays visible in WebKit even for a single sample.
      paths[ok===false?"error":"ok"] += `M${cx.toFixed(3)} ${us-(yZoom?.[0] ?? 0)}h0.01`;
    }
    return paths;
  });
</script>
<dialog aria-label={"Raw response times for "+name} use:modal oncancel={onClose}>
  <header><h2>{name}</h2><ChartClock {absolute} onChange={onTimeChange}/>{#if zoom || yZoom}<button onclick={reset}>Reset zoom</button>{/if}{#if zoom}<button onclick={()=>onZoomAll(zoom!)}>Zoom All</button>{/if}<button onclick={onClose}>Close</button></header>
  <p>Raw response times · {#if loading}<span class="loading" role="status"><i aria-hidden="true"></i>Loading {total ? total.toLocaleString()+" " : ""}samples…</span>{:else}{points.length.toLocaleString()} of {Math.max(points.length,total).toLocaleString()} samples{/if} · <span class="ok">Success</span> / <span class="bad">Error</span></p>
    <svg use:dragTime={{left:65,right:705,top:32,bottom:252,range,select:onZoom,vertical:{range:yRange,select:r=>{if(r[1]-r[0]>=1)yZoom=r;}}}} onpointermove={hover} onpointerdown={()=>pointer=null} onpointercancel={()=>pointer=null} onpointerleave={()=>pointer=null} ondblclick={reset} viewBox="0 0 770 296" role="img" aria-label="Individual response times by completion time">
      <text x="65" y="19">{score ? "Score" : "Response time (ms)"}</text>
      <defs>
        <clipPath id={clip}><rect x="63" y="30" width="644" height="224"/></clipPath>
        <clipPath id={clip+"-axis"}><rect x="0" y="23" width="705" height="238"/></clipPath>
      </defs>
      <g clip-path={"url(#"+clip+"-axis)"}>
      {#each yTicks as {value,opacity} (value)}
        {@const pos = y(value*1000)}
        <line x1="65" x2="705" y1={pos} y2={pos} {opacity}/>
        <text x="59" y={pos+4} text-anchor="end" {opacity}>{score ? (value/1000).toFixed(3) : yZoom ? Number(value.toFixed(3)) : formatChartMetric(value,"ms",timingDecimals)}</text>
      {/each}
      </g>
      <g clip-path={"url(#"+clip+")"} opacity={loading ? 0.4 : 1}>
        <g transform={`translate(65,252) scale(${dotSpan/(range[1]-range[0])},${-pixelsPerUs})`}>
          <path d={dots.ok} stroke="#41ae86" vector-effect="non-scaling-stroke" stroke-width="3" stroke-linecap="round" fill="none"/>
          <path d={dots.error} stroke="#e35f61" vector-effect="non-scaling-stroke" stroke-width="3" stroke-linecap="round" fill="none"/>
        </g>
      </g>
      {#each ticks as tick}{#if tick.seconds <= range[1]}<line x1={x(tick.seconds)} x2={x(tick.seconds)} y1="252" y2="257"/><text x={x(tick.seconds)} y="279" text-anchor="middle">{tick.label}</text>{/if}{/each}
      {#if nearest}
        {@const sampleX = x(nearest.seconds)}
        {@const sampleY = y(nearest.us)}
        <g class="sample-tip" pointer-events="none">
          <circle cx={sampleX} cy={sampleY} r="5" fill="none" stroke={nearest.ok ? "#41ae86" : "#e35f61"} stroke-width="2"/>
          <g transform={`translate(${sampleX > 525 ? sampleX - 175 : sampleX + 8},${sampleY > 200 ? sampleY - 46 : sampleY + 7})`}>
            <rect width="167" height="40" rx="4"/>
            <text x="8" y="16">{nearest.time} · {nearest.ms}</text>
            <text x="8" y="32">{nearest.ok ? "Success" : "Error"}</text>
          </g>
        </g>
      {/if}
      {#if !points.length}<text x="385" y="148" text-anchor="middle">{emptyMessage ?? "Waiting for raw samples."}</text>{/if}
    </svg>

</dialog>
<script module lang="ts">
  function modal(el:HTMLDialogElement){el.showModal();}
</script>
<style>
  .sample-tip rect{fill:var(--panel);stroke:var(--line)} .sample-tip text{fill:var(--text)}
  .loading i{display:inline-block;width:8px;height:8px;margin-right:5px;border:1.5px solid var(--line);border-top-color:var(--accent);border-radius:50%;vertical-align:-1px;animation:scatter-spin .8s linear infinite}@keyframes scatter-spin{to{transform:rotate(360deg)}}@media(prefers-reduced-motion:reduce){.loading i{animation:none;border-color:var(--accent)}}
  .ok{color:#41ae86}.bad{color:#e35f61}svg{touch-action:none;user-select:none}h2{margin-right:auto!important}header{gap:6px}
  dialog{width:min(900px,90vw);background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:8px;padding:16px}dialog::backdrop{background:#0008}header{display:flex;justify-content:space-between;align-items:center}h2{font-size:17px;margin:0}p{font-size:12px;color:var(--dim)}svg{display:block;width:100%}svg text{fill:var(--dim);font:12px var(--mono)}line{stroke:var(--line)}
</style>
