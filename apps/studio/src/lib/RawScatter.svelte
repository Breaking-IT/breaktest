<script lang="ts">
  import ChartClock from "./ChartClock.svelte";
  import {niceStep} from "./live-chart";
  import type {RawPoint} from "./backend";
  import {dragTime,timeAxis,type TimeRange} from "./chart-time";
  let {running,name,points,total,onClose,startMs,timingDecimals,absolute,onTimeChange,zoom,onZoom,onZoomAll,onReset}:{
    running:boolean;name:string;points:RawPoint[];total:number;onClose:()=>void;startMs:number;timingDecimals:number;absolute:boolean;onTimeChange:(v:boolean)=>void;
    zoom:TimeRange|null;onZoom:(r:TimeRange)=>void;onZoomAll:(r:TimeRange)=>void;onReset:()=>void;
  }=$props();
  let now=$state(0);
  $effect(()=>{
    if(!running || zoom)return;
    let frame=0;
    function advance(){ now=Date.now(); frame=requestAnimationFrame(advance); }
    advance();
    return ()=>cancelAnimationFrame(frame);
  });
  const end=$derived(Math.max(1, (Math.max(points.at(-1)?.[0] ?? startMs,running ? now : 0)-startMs)/1000));
  const range=$derived<TimeRange>(zoom ?? [0,end]);
  const ticks=$derived(timeAxis(range,startMs,absolute));
  const x=(s:number)=>65+640*(s-range[0])/(range[1]-range[0]);
  const step=$derived(Math.max(10 ** -timingDecimals, niceStep(points.reduce((v,p)=>Math.max(v,p[1]/1000),0)/4)));
  const dots=$derived.by(()=>{
    const paths={ok:"",error:""};
    for(const [at,us,ok] of points){
      const seconds=(at-startMs)/1000;
      if(zoom && (seconds<zoom[0] || seconds>zoom[1]))continue;
      paths[ok===false?"error":"ok"]+="M"+seconds.toFixed(3)+" "+(252-220*us/1000/(4*step)).toFixed(2)+"h0";
    }
    return paths;
  });
</script>
<dialog aria-label={"Raw response times for "+name} use:modal oncancel={onClose}>
  <header><h2>{name}</h2><ChartClock {absolute} onChange={onTimeChange}/>{#if zoom}<button onclick={()=>onZoomAll(zoom!)}>Zoom All</button>{/if}<button onclick={onClose}>Close</button></header>
  <p>Raw response times · {points.length.toLocaleString()} of {Math.max(points.length,total).toLocaleString()} samples · <span class="ok">Success</span> / <span class="bad">Error</span></p>
  {#if points.length}
    <svg use:dragTime={{left:65,right:705,top:32,bottom:252,range,select:onZoom}} ondblclick={onReset} viewBox="0 0 770 296" role="img" aria-label="Individual response times by completion time">
      <text x="65" y="19">Response time (ms)</text>
      {#each [0,1,2,3,4] as i}<line x1="65" x2="705" y1={252-i*55} y2={252-i*55}/><text x="59" y={256-i*55} text-anchor="end">{(i*step).toLocaleString(undefined, { maximumFractionDigits: timingDecimals })}</text>{/each}
      <g transform={`translate(${x(0)},0) scale(${640/(range[1]-range[0])},1)`}>
      <path d={dots.ok} fill="none" stroke="#41ae86" stroke-width="3" vector-effect="non-scaling-stroke" stroke-linecap="round"/>
      <path d={dots.error} fill="none" stroke="#e35f61" stroke-width="3" vector-effect="non-scaling-stroke" stroke-linecap="round"/>
      </g>
      {#each ticks as tick}<line x1={x(tick.seconds)} x2={x(tick.seconds)} y1="252" y2="257"/><text x={x(tick.seconds)} y="279" text-anchor="middle">{tick.label}</text>{/each}
    </svg>
  {:else}<p>Waiting for raw samples.</p>{/if}
</dialog>
<script module lang="ts">
  function modal(el:HTMLDialogElement){el.showModal();}
</script>
<style>
  .ok{color:#41ae86}.bad{color:#e35f61}svg{touch-action:none;user-select:none}h2{margin-right:auto!important}header{gap:6px}
  dialog{width:min(900px,90vw);background:var(--panel);color:var(--text);border:1px solid var(--line);border-radius:8px;padding:16px}dialog::backdrop{background:#0008}header{display:flex;justify-content:space-between;align-items:center}h2{font-size:17px;margin:0}p{font-size:12px;color:var(--dim)}svg{display:block;width:100%}svg text{fill:var(--dim);font:12px var(--mono)}line{stroke:var(--line)}
</style>
