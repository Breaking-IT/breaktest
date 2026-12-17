<script lang="ts">
  import { untrack } from "svelte";
  import { ChartScale } from "./chart-scale";
  import ChartClock from "./ChartClock.svelte";
  import {formatChartMetric, niceStep} from "./live-chart";
  import {drawSamples,nearestSample,pixel,samplesCaption,type RawSamples} from "./raw-samples";
  import {dragTime,liveTickEnd,timeAxis,timeLabel,type TimeRange} from "./chart-time";
  let {running,emptyMessage,endSeconds,name,samples,total,onClose,startMs,timingDecimals,absolute,onTimeChange,zoom,onZoom,onZoomAll,onReset,score=false,loading=false}:{
    /** The points hold a score times 1000 (CLS): shown as the score. */
    score?:boolean;
    /** The samples of the period shown are still being read: those shown are of the one before. */
    loading?:boolean;
    emptyMessage?:string;endSeconds?:number;running:boolean;name:string;samples:RawSamples;total:number;onClose:()=>void;startMs:number;timingDecimals:number;absolute:boolean;onTimeChange:(v:boolean)=>void;
    zoom:TimeRange|null;onZoom:(r:TimeRange)=>void;onZoomAll:(r:TimeRange)=>void;onReset:()=>void;
  }=$props();
  const end=$derived(Math.max(running ? 0.025 : 1, endSeconds ?? 0, ((samples.length ? samples.at[samples.length-1] : startMs)-startMs)/1000));
  const range=$derived<TimeRange>(zoom ?? [0,end]);
  // Tick labels and nearest-sample lookup need at most one refresh per second.
  const axisEnd=$derived(running ? liveTickEnd(end) : end);
  const ticks=$derived(timeAxis(zoom ?? [0,axisEnd],startMs,absolute));
  const x=(s:number)=>65+640*(s-range[0])/(range[1]-range[0]);
  const slowest=$derived.by(()=>{let max=0;for(const us of samples.us)if(us>max)max=us;return max;});
  const step=$derived(Math.max(10 ** -timingDecimals, niceStep(slowest/1000/4)));
  const clip = $props.id();
  const scale = new ChartScale();
  $effect.pre(() => scale.update(step,0,samples.length > 0));
  let yZoom = $state<TimeRange|null>(null);
  const yRange = $derived<TimeRange>(yZoom ?? [0,4000*scale.current.step]);
  const pixelsPerUs = $derived(220/(yRange[1]-yRange[0]));
  const y = (us:number) => 252 - (us-yRange[0])*pixelsPerUs;
  const yTicks = $derived.by(() => {
    if (!yZoom) return scale.current.ticks;
    const step=Math.max(score ? 0 : 10 ** -timingDecimals, niceStep((yZoom[1]-yZoom[0])/4000));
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
    const {at,us,ok}=samples;
    const best = nearestSample(samples, from, to, bottom, top, scaleX, scaleY, px, py);
    if (best < 0) return null;
    // A sample ends at an exact moment: to the millisecond, at any zoom.
    const seconds = (at[best] - startMs) / 1000;
    return {seconds, us:us[best], time:timeLabel(seconds,startMs,absolute,true), ms:score ? (us[best]/1e6).toFixed(3) : formatChartMetric(us[best]/1000,"ms",timingDecimals)+" ms", ok:ok[best] !== 0};
  });
  // The dots are drawn on a canvas over the plot's clip area (63-707 by 30-254 of the
  // chart's 770 by 296), with the 2 units of margin around the plot (65-705 by 32-252).
  let canvas = $state<HTMLCanvasElement>();
  let size = $state({width:0,height:0});
  $effect(() => {
    if (!canvas) return;
    const observer = new ResizeObserver(() => {
      const ratio = devicePixelRatio || 1;
      size = {width:Math.round(canvas!.clientWidth*ratio), height:Math.round(canvas!.clientHeight*ratio)};
    });
    observer.observe(canvas);
    return () => observer.disconnect();
  });
  const colors: [number, number] = [pixel("#41ae86"), pixel("#e35f61")];
  $effect(() => {
    const {width,height} = size;
    if (!canvas || !width || !height) return;
    if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
    const context = canvas.getContext("2d");
    if (!context) return;
    const [lo,hi] = range, [bottom,top] = yRange;
    const marginX = 2*(hi-lo)/640, marginY = 2*(top-bottom)/220;
    const image = context.createImageData(width, height);
    // Dots of 3 CSS pixels across, as the chart's other markers.
    drawSamples(image, samples, startMs+(lo-marginX)*1000, startMs+(hi+marginX)*1000, bottom-marginY, top+marginY, 1.5*width/canvas.clientWidth, colors);
    context.putImageData(image, 0, 0);
  });
</script>
<dialog aria-label={"Raw response times for "+name} use:modal oncancel={onClose}>
  <header><h2>{name}</h2><ChartClock {absolute} onChange={onTimeChange}/>{#if zoom || yZoom}<button onclick={reset}>Reset zoom</button>{/if}{#if zoom}<button onclick={()=>onZoomAll(zoom!)}>Zoom All</button>{/if}<button onclick={onClose}>Close</button></header>
  <p>Raw response times · {#if loading}<span class="loading" role="status"><i aria-hidden="true"></i>Loading {total ? total.toLocaleString()+" " : ""}samples…</span>{:else}{samplesCaption(samples,total)}{/if} · <span class="ok">Success</span> / <span class="bad">Error</span></p>
  <div class="plot">
    <svg use:dragTime={{left:65,right:705,top:32,bottom:252,range,select:onZoom,vertical:{range:yRange,select:r=>{if(r[1]-r[0]>=1)yZoom=r;}}}} onpointermove={hover} onpointerdown={()=>pointer=null} onpointercancel={()=>pointer=null} onpointerleave={()=>pointer=null} ondblclick={reset} viewBox="0 0 770 296" role="img" aria-label="Individual response times by completion time">
      <text x="65" y="19">{score ? "Score" : "Response time (ms)"}</text>
      <defs>
        <clipPath id={clip+"-axis"}><rect x="0" y="23" width="705" height="238"/></clipPath>
      </defs>
      <g clip-path={"url(#"+clip+"-axis)"}>
      {#each yTicks as {value,opacity} (value)}
        {@const pos = y(value*1000)}
        <line x1="65" x2="705" y1={pos} y2={pos} {opacity}/>
        <text x="59" y={pos+4} text-anchor="end" {opacity}>{score ? (value/1000).toFixed(3) : formatChartMetric(value,"ms",timingDecimals)}</text>
      {/each}
      </g>
      {#each ticks as tick}{#if tick.seconds <= range[1]}<line x1={x(tick.seconds)} x2={x(tick.seconds)} y1="252" y2="257"/><text x={x(tick.seconds)} y="279" text-anchor="middle">{tick.label}</text>{/if}{/each}
    </svg>
    <canvas bind:this={canvas} class:loading aria-hidden="true"></canvas>
    <svg class="overlay" viewBox="0 0 770 296" aria-hidden="true">
      {#if nearest}
        {@const sampleX = x(nearest.seconds)}
        {@const sampleY = y(nearest.us)}
        {@const width = Math.max(167, 16 + 7.3 * (nearest.time.length + 3 + nearest.ms.length))}
        <g class="sample-tip" pointer-events="none">
          <circle cx={sampleX} cy={sampleY} r="5" fill="none" stroke={nearest.ok ? "#41ae86" : "#e35f61"} stroke-width="2"/>
          <g transform={`translate(${sampleX > 705 - width - 13 ? sampleX - width - 8 : sampleX + 8},${sampleY > 200 ? sampleY - 46 : sampleY + 7})`}>
            <rect {width} height="40" rx="4"/>
            <text x="8" y="16">{nearest.time} · {nearest.ms}</text>
            <text x="8" y="32">{nearest.ok ? "Success" : "Error"}</text>
          </g>
        </g>
      {/if}
      {#if !samples.length}<text x="385" y="148" text-anchor="middle">{emptyMessage ?? "Waiting for raw samples."}</text>{/if}
    </svg>
  </div>

</dialog>
<script module lang="ts">
  function modal(el:HTMLDialogElement){el.showModal();}
</script>
<style>
  .sample-tip rect{fill:var(--panel);stroke:var(--line)} .sample-tip text{fill:var(--text)}
  .loading i{display:inline-block;width:8px;height:8px;margin-right:5px;border:1.5px solid var(--line);border-top-color:var(--accent);border-radius:50%;vertical-align:-1px;animation:scatter-spin .8s linear infinite}@keyframes scatter-spin{to{transform:rotate(360deg)}}@media(prefers-reduced-motion:reduce){.loading i{animation:none;border-color:var(--accent)}}
  .plot{position:relative}.plot canvas{position:absolute;left:calc(100% * 63 / 770);top:calc(100% * 30 / 296);width:calc(100% * 644 / 770);height:calc(100% * 224 / 296);pointer-events:none}.plot canvas.loading{opacity:.4}.overlay{position:absolute;inset:0;pointer-events:none}
  .ok{color:#41ae86}.bad{color:#e35f61}svg{touch-action:none;user-select:none}h2{margin-right:auto!important}header{gap:6px}
  dialog{width:min(900px,90vw);background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:8px;padding:16px}dialog::backdrop{background:#0008}header{display:flex;justify-content:space-between;align-items:center}h2{font-size:17px;margin:0}p{font-size:12px;color:var(--dim)}svg{display:block;width:100%}svg text{fill:var(--dim);font:12px var(--mono)}line{stroke:var(--line)}
</style>
