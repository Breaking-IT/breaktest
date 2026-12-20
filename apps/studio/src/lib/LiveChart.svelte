<script lang="ts">
  import Dropdown from "./Dropdown.svelte";
  import { untrack } from "svelte";
  import { prefersReducedMotion, Tween } from "svelte/motion";
  import { sharedCrosshair, type createChartCursor } from "./chart-crosshair";
  import { ChartScale } from "./chart-scale";
  import ChartClock from "./ChartClock.svelte";
  import { stackStats, stackedLines, formatChartMetric, inThroughputUnit, isolatedPoints, niceStep, throughputPeak, throughputUnit, type Series, type Unit } from "./live-chart";
  import {dragTime,liveTickEnd,timeAxis,timeLabel,type TimeRange} from "./chart-time";
  import { axisForClick, fromTimestamp, roundValue } from "./annotation-graphs";
  import type { Annotation } from "./backend";
  let {annotations=[],onAnnotate,onEditAnnotation,onDeleteAnnotation,chartCursor,title,note,legendLabel,stacked=false,bucketEnd,resolution,times,series:rawSeries,cpuCounts,legendSeries:rawLegendSeries,running,starts,reportedEnd,liveSeconds,startMs,timingDecimals,comparisonDigits,absolute,onTimeChange,loading=false,pending,zoom,anyZoom,onZoom,onZoomAll,onReset,picked,onPick}:{
    cpuCounts?: (number|null|undefined)[]; chartCursor: ReturnType<typeof createChartCursor>; title:string; note?:string; legendLabel:string; stacked?:boolean; bucketEnd?:number; resolution?:string; times:number[]; series:Series[]; startMs:number;timingDecimals:number;comparisonDigits?:number[];absolute:boolean;onTimeChange?:(v:boolean)=>void;
    running: boolean; starts:number[]; reportedEnd:number; liveSeconds?:number; legendSeries?: Series[]; loading?: boolean;
    /** What the chart is waiting for while it shows what it had (the samples of a zoom). */
    pending?: string;
    zoom:TimeRange|null;anyZoom:boolean;onZoom:(r:TimeRange)=>void;onZoomAll:(r:TimeRange)=>void;onReset:()=>void;
    /** The series picked in the legend, when the page keeps them (null: all), and its
     * handler of what the user picks. */
    picked?:string[]|null;onPick?:(names:string[]|null)=>void;
    /** Notes pinned to this graph. They are shown as pins; without `onAnnotate` the chart is read-only.
     * A note with `xValue` is placed at that second of the chart's clock, else by its timestamp. */
    annotations?:Annotation[];
    /** Cmd/Ctrl-click in the plot opens a note editor; saving calls this with the clicked time (seconds on
     * the chart's clock), value and axis. A rejection is shown in the editor. */
    onAnnotate?:(note:{t:number;value:number;yAxisIndex:number;text:string})=>void|Promise<void>;
    /** Saving the text of an existing pin; deleting it. Without them the pin cannot be edited / deleted. */
    onEditAnnotation?:(id:string,text:string)=>void|Promise<void>;
    onDeleteAnnotation?:(id:string)=>void|Promise<void>;
  }=$props();
  let selected = $state<string[] | null>(null);
  $effect.pre(()=>{ if (picked !== undefined) selected = picked; });
  function choose(next:string[]|null) { selected=next; onPick?.(next); }
  const group = (s:Series) => s.comparison?.group ?? s.name;
  const visible = (name:string) => selected === null || selected.includes(name);
  let totalCpu = $state(true);
  const canNormalize = $derived(!!cpuCounts?.length && rawSeries.length > 0 && rawSeries.every(s => (cpuCounts?.[s.comparison?.side ?? 0] ?? 0) > 0));
  let bitsPerSecond = $state(false);
  const isThroughput = $derived(rawSeries.some(s => s.unit === "KiB/s"));
  let stackLines = $state(false);
  const stackable = $derived((isThroughput || !!cpuCounts || rawSeries[0]?.unit==="MiB") && rawSeries.some((s,i) =>
    rawSeries.slice(0,i).some(other => other.comparison?.side === s.comparison?.side)));
  const lineStack = $derived(stackable && stackLines);
  const normalized = $derived(totalCpu && canNormalize ? rawSeries.map(s => {
    const count = cpuCounts![s.comparison?.side ?? 0]!;
    return {...s, values: s.values.map(value => value === null ? null : value / count)};
  }) : rawSeries);
  const cumulative = $derived(lineStack ? stackedLines(normalized, visible) : null);
  const coordinates = $derived(cumulative?.lines ?? normalized);
  const throughput = $derived(isThroughput ? throughputUnit(throughputPeak([...coordinates, ...(rawLegendSeries ?? [])]), bitsPerSecond) : null);
  const legendSeries = $derived(throughput ? rawLegendSeries?.map(s => inThroughputUnit(s, throughput)) : rawLegendSeries);
  const series = $derived(throughput ? normalized.map(s => inThroughputUnit(s, throughput)) : normalized);
  const plotted = $derived(!lineStack ? series : throughput ? coordinates.map(s => inThroughputUnit(s, throughput)) : coordinates);
  const totals = $derived(cumulative?.sums.map((values,side)=>{
    const row=rawSeries.find(s=>s.comparison?.side===side);
    return stackStats(values,row?.comparison?.starts ?? starts,row?.times?.at(-1) ?? bucketEnd ?? reportedEnd,throughput?.factor);
  }));
  const clip=$props.id();
  function doubleClick(event:MouseEvent){
    if(event.metaKey || event.ctrlKey || (event.target as Element).closest("button,table,label,select,form,[role=button]"))return;
    pointer=null;
    if(anyZoom)onReset();else if(expanded)closeLarge();else expanded=true;
  }
  function select(name:string, toggle:boolean) {
    if (!toggle) { choose([name]); return; }
    const current=selected ?? series.map(group);
    const next=current.includes(name) ? current.filter(n=>n!==name) : [...current,name];
    choose(series.every(s=>next.includes(group(s))) ? null : next);
  }
  let expanded = $state(false);
  let card:HTMLElement;
  let expandButton:HTMLButtonElement;
  function openLarge(el:HTMLDialogElement) { pointer=null; editing=null; pinTip=null; el.showModal(); }
  function dialogCancel(event:Event) { if (editing) { event.preventDefault(); editing=null; } else closeLarge(); }
  function closeLarge() { pointer=null; editing=null; pinTip=null; expanded=false; requestAnimationFrame(()=>expandButton?.focus()); }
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
  // Only the moving endpoint is interpolated. History, legend and tooltip use measured data.
  const latest = $derived(times.at(-1) ?? 0);
  type Endpoint = { time: number; values: Map<string, number | null | undefined> };
  const endpoint = new Tween<Endpoint>({time: 0, values: new Map()}, {
    interpolate(from, to) {
      return fraction => {
        const values: Endpoint["values"] = new Map();
        for (const [name, last] of to.values) {
          const first = from.values.get(name);
          values.set(name, first == null || last == null ? last : first + (last-first)*fraction);
        }
        return {time: from.time + (to.time-from.time)*fraction, values};
      };
    },
  });
  let previous: {time:number; end:number; startMs:number} | undefined;
  $effect.pre(() => {
    const live = running && !zoom && !prefersReducedMotion.current;
    // Empty buckets still advance the axis. Only the values need samples to interpolate.
    const duration = live && previous && previous.startMs === startMs
      && reportedEnd > previous.end && latest >= previous.time && (times.at(-2) ?? 0) <= previous.time
      ? Math.min(1000, (reportedEnd-previous.end)*1000) : 0;
    previous = live && times.length ? {time:latest, end:reportedEnd, startMs} : undefined;
    const values = new Map(plotted.map(s => [s.name, s.values.at(-1)]));
    void endpoint.set({time:latest, values}, {duration});
  });
  // Normalize saved paths against the measured domain once per report. Only their
  // transform and the live edge move between reports.
  const measuredEnd = $derived(running ? Math.max(0.1,reportedEnd) : reportedEnd || 1);
  // Present the live axis just behind wall time so a one-second sample tween stays near the edge.
  const liveEdge = $derived(liveSeconds === undefined ? measuredEnd :
    Math.max(0.025, endpoint.current.time, liveSeconds - Math.min(0.9, liveSeconds * 0.45)));
  const range=$derived<TimeRange>(zoom ?? [0, liveEdge]);
  const measuredRange=$derived<TimeRange>(zoom ?? [0,measuredEnd]);
  // Only label positions move per frame. Choose labels on a coarser clock.
  const tickEnd = $derived(liveSeconds === undefined || zoom ? measuredEnd : liveTickEnd(range[1]));
  const units = $derived([...new Set(series.map(s => s.unit))]);
  const showMin = $derived(units.includes("ms"));
  const showMax = $derived(units.some(unit => unit !== "errors"));
  const showAvg = $derived(showMax && !units.includes("VU"));
  const showTotal = $derived(units.includes("errors"));
  const peak = (s: Series) => s.values.reduce<number | null>((m,v) => v === null ? m : Math.max(m ?? v, v), null);
  const legendByName = $derived(legendSeries ? new Map(legendSeries.map(s => [s.name, s])) : null);
  const rows = $derived(series.map((s,i) => ({
    ...s, color: s.color ?? (!stacked && s.unit==="errors" ? "#e35f61" : colors[i % colors.length]), last: s.values.at(-1),
    peak: peak(s),
  })));
  const legend = $derived(rows.map(row => {
    const s = legendByName ? legendByName.get(row.name) : row;
    const sum = s?.values.reduce<number>((total, v) => total + (v ?? 0), 0) ?? 0;
    return { ...row, min: s?.min,
      mean: s && (s.avg !== undefined ? s.avg : s.values.some(v => v != null) ? sum / s.values.filter(v => v != null).length : null),
      max: s && (s.max !== undefined ? s.max : s === row ? row.peak : peak(s)),
      total: row.unit === "errors" ? sum : null,
    };
  }));
  const pairs = $derived.by(() => {
    const groups = new Map<string, (typeof legend[number] | undefined)[]>();
    for (const row of legend) {
      if (!row.comparison) continue;
      const name = group(row);
      const pair = groups.get(name) ?? [];
      pair[row.comparison.side] = row;
      groups.set(name, pair);
    }
    return groups;
  });
  const stats = $derived([
    ...(showMin ? ["min" as const] : []), ...(showAvg ? ["mean" as const] : []),
    ...(showMax ? ["max" as const] : []), ...(showTotal ? ["total" as const] : []),
  ]);
  const statNames = {min:"Min", mean:"Avg", max:"Max", total:"Total"};
  // A narrow legend drops the unit from its headers (the axis shows it) to leave room for names.
  const compactLegend = $derived(width < 360);
  const statHeader = (stat:keyof typeof statNames) => statNames[stat]+(stat !== "total" && units.length===1 ? " ("+unitLabel(units[0])+")" : "");
  type SortKey = "name" | keyof typeof statNames;
  let sort = $state<{key:SortKey; side:number; ascending:boolean}>({key:"name", side:0, ascending:true});
  function sortBy(key:SortKey, side:number) {
    const same = sort.key === key && sort.side === side;
    sort = {key, side, ascending:same ? !sort.ascending : key === "name"};
  }
  type LegendRow = typeof legend[number];
  function compare(aName:string, bName:string, a?:LegendRow, b?:LegendRow) {
    const names = aName.localeCompare(bName);
    const {key, ascending} = sort;
    if (key === "name") return ascending ? names : -names;
    const value = (row?:LegendRow) => row && (row.unit !== "errors" || key === "total") ? row[key] : null;
    const left = value(a), right = value(b);
    if (left == null || !Number.isFinite(left)) return right == null || !Number.isFinite(right) ? names : 1;
    if (right == null || !Number.isFinite(right)) return -1;
    return (ascending ? left - right : right - left) || names;
  }
  const sortedRows = $derived(pairs.size ? [] : [...legend].sort((a,b) => compare(a.name,b.name,a,b)));
  const sortedPairs = $derived([...pairs].sort(([a,left],[b,right]) => compare(a,b,left[sort.side],right[sort.side])));
  const plotRows=$derived(lineStack ? rows.map((r,i)=>({...r,values:plotted[i].values,peak:peak(plotted[i])})) :
    [...rows.filter(r=>r.unit==="errors"),...rows.filter(r=>r.unit!=="errors")]);
  const plottedByName = $derived(lineStack ? new Map(plotted.map(s=>[s.name,s.values])) : null);
  const stack = $derived.by(() => {
    const offsets = new Map<string,number[]>(), totals:number[] = [];
    let max = 0;
    if (stacked) for (const row of rows.filter(r => visible(group(r)))) {
      offsets.set(row.name, row.values.map((value,i) => {
        const base = totals[i] ?? 0;
        totals[i] = base + (value ?? 0);
        max = Math.max(max, totals[i]);
        return base;
      }));
    }
    return {offsets,max};
  });
  const unitLabel = (unit:Unit) => unit === "samples/s" ? "RPS" : unit;
  const metric = (value:number|null|undefined, unit:Unit) => formatChartMetric(value, unit, timingDecimals);
  const scales = new Map<Unit, ChartScale>();
  const axes = $derived(units.map(unit => {
    let scale = scales.get(unit);
    if (!scale) { scale = new ChartScale(); scales.set(unit,scale); }
    const measured = plotRows.filter(r => r.unit === unit && r.peak !== null);
    const max = stacked ? stack.max : measured.reduce((m,r) => visible(group(r)) ? Math.max(m,r.peak ?? 0) : m, 0);
    const minStep = unit === "ms" ? 10 ** -timingDecimals : unit === "RPS" ? 0.1 : unit === "VU" || unit === "errors" ? 1 : 0;
    const step = Math.max(minStep, niceStep(max/4));
    const labels = [0,1,2,3,4].map(i => labelWidth(metric(i*step,unit)));
    const gutter = 2*labelInset + 2*tickGap + Math.max(...labels);
    return {unit,scale,step,gutter,measured:measured.length > 0};
  }));
  $effect.pre(() => {
    for (const axis of axes) axis.scale.update(axis.step,axis.gutter,axis.measured);
  });
  const left = $derived(axes[0]?.scale.current.gutter ?? labelInset);
  const right = $derived(width - (axes[1]?.scale.current.gutter ?? labelInset));
  const measuredWidth = $derived(Math.max(1,width - (axes[0]?.gutter ?? labelInset) - (axes[1]?.gutter ?? labelInset)));
  // Fewer time labels in a narrow plot, so neighbours never overlap.
  const ticks=$derived(timeAxis(zoom ?? [0,tickEnd],startMs,absolute,measuredWidth));
  const x = (t:number) => left + (right-left)*(t-range[0])/(range[1]-range[0]);
  const measuredX = (t:number) => measuredWidth*(t-measuredRange[0])/(measuredRange[1]-measuredRange[0]);
  const historyScale = $derived((right-left)/measuredWidth*(measuredRange[1]-measuredRange[0])/(range[1]-range[0]));
  const pixelsPerUnit = (unit:Unit) => (bottom-top)/(4*scales.get(unit)!.current.step);
  const y = (v:number,u:Unit) => bottom - v*pixelsPerUnit(u);
  let pointer = $state<{x:number;y:number;cx:number;cy:number}|null>(null);
  function hover(event:PointerEvent) {
    if (event.buttons || event.pointerType === "touch" || editing) { pointer=null; return; }
    const transform=(event.currentTarget as SVGSVGElement).getScreenCTM();
    if(!transform) return;
    const p=new DOMPoint(event.clientX,event.clientY).matrixTransform(transform.inverse());
    pointer=p.x>=left && p.x<=right && p.y>=top && p.y<=bottom ? {x:p.x,y:p.y,cx:event.clientX,cy:event.clientY} : null;
  }
  // Notes pinned to the chart: placed by the time and value they were made at, on their own axis.
  type Note = {id?:string; t:number; value:number; yAxisIndex:number; cx:number; cy:number};
  let editing = $state<Note|null>(null);
  let draft = $state(""), noteError = $state(""), saving = $state(false);
  let pinTip = $state<{id:string;cx:number;cy:number}|null>(null);
  let editorWidth = $state(0), editorHeight = $state(0), pinTipWidth = $state(0), pinTipHeight = $state(0);
  const mac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
  // Numbered in the order they were made, as enterprise numbers its pins.
  const comparing = $derived(rawSeries.some(s => s.comparison));
  const pins = $derived(annotations.flatMap((a,i) => {
    const t = a.xValue ?? fromTimestamp(startMs, a.timestamp);
    if (t === null || !Number.isFinite(t) || !Number.isFinite(a.value) || t < range[0] || t > range[1] || !axes.length) return [];
    return [{a, n:i+1, t, unit:(axes[a.yAxisIndex ?? 0] ?? axes[0]).unit}];
  }));
  const pinTipPin = $derived(pinTip ? pins.find(p => p.a.id === pinTip!.id) : undefined);
  function annotate(event:MouseEvent) {
    if (!onAnnotate || event.button !== 0 || !(event.metaKey || event.ctrlKey) || !axes.length) return;
    const transform=(event.currentTarget as SVGSVGElement).getScreenCTM();
    if(!transform) return;
    const p=new DOMPoint(event.clientX,event.clientY).matrixTransform(transform.inverse());
    if (p.x<left || p.x>right || p.y<top || p.y>bottom) return;
    event.preventDefault();
    let t=range[0]+(p.x-left)*(range[1]-range[0])/(right-left);
    let yAxisIndex=0, value=roundValue((bottom-p.y)/pixelsPerUnit(axes[0].unit));
    // With two y-axes a free click is ambiguous, so the note goes on the nearest line at
    // that time, with that line's axis and value: it stays on the line when the axes rescale.
    const near=(axes.length > 1 || comparing) && !stacked ? samplesAt(p.x,p.y)?.closest : undefined;
    const axis=near ? axes.findIndex(a => a.unit === near.unit) : -1;
    if (near && axis >= 0) { t=near.time; yAxisIndex=axis; value=roundValue(near.value); }
    else if (axes.length > 1) { yAxisIndex=axisForClick(p.x,left,right,axes.length); value=roundValue((bottom-p.y)/pixelsPerUnit(axes[yAxisIndex].unit)); }
    pointer=null; pinTip=null; draft=""; noteError="";
    editing={t,value,yAxisIndex,cx:event.clientX,cy:event.clientY};
  }
  function openPin(event:Event, a:Annotation) {
    event.stopPropagation();
    if (!onEditAnnotation && !onDeleteAnnotation) return;
    const box=(event.currentTarget as Element).getBoundingClientRect();
    pointer=null; pinTip=null; draft=a.text; noteError="";
    editing={id:a.id,t:0,value:a.value,yAxisIndex:a.yAxisIndex ?? 0,cx:box.left+box.width/2,cy:box.bottom};
  }
  function showPin(event:Event, a:Annotation) {
    if (editing) return;
    const box=(event.currentTarget as Element).getBoundingClientRect();
    pointer=null; pinTip={id:a.id,cx:box.right,cy:box.bottom};
  }
  async function saveNote(event:SubmitEvent) {
    event.preventDefault();
    const text=draft.trim();
    if (!editing || !text || saving) return;
    saving=true; noteError="";
    try {
      if (editing.id) await onEditAnnotation?.(editing.id,text);
      else await onAnnotate?.({t:editing.t,value:editing.value,yAxisIndex:editing.yAxisIndex,text});
      editing=null;
    } catch (error) { noteError=String(error); }
    finally { saving=false; }
  }
  async function deleteNote() {
    if (!editing?.id || saving) return;
    saving=true; noteError="";
    try { await onDeleteAnnotation?.(editing.id); editing=null; }
    catch (error) { noteError=String(error); }
    finally { saving=false; }
  }
  function noteKey(event:KeyboardEvent) {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); editing=null; }
    else if (event.key === "Enter" && !event.shiftKey && !event.isComposing) { event.preventDefault(); (event.currentTarget as HTMLElement).closest("form")?.requestSubmit(); }
  }
  // The editor floats in the top layer, so it also shows above the enlarged dialog. A press outside it cancels.
  function noteEditor(el:HTMLElement) {
    const dismiss = (e:PointerEvent) => { if (!el.contains(e.target as Node)) editing=null; };
    el.showPopover();
    el.querySelector("textarea")?.focus();
    window.addEventListener("pointerdown", dismiss, true);
    return { destroy() { window.removeEventListener("pointerdown", dismiss, true); try { el.hidePopover(); } catch { /* gone */ } }};
  }
  function popup(el:HTMLElement) { el.showPopover(); return { destroy() { try { el.hidePopover(); } catch { /* gone */ } }}; }
  const hovered = $derived(pointer ? samplesAt(pointer.x,pointer.y) : null);
  /** The samples under plot position (px,py): up to ten, plus the series closest to py. */
  function samplesAt(px:number, py:number) {
    if(!times.length) return null;
    const [from,to] = untrack(() => range);
    const at = untrack(() => from + (px-left)*(to-from)/(right-left));
    const lastTime = untrack(() => endpoint.current.time);
    const sampleTime = (i:number) => i === times.length-1 ? lastTime : times[i];
    let lo=0,hi=times.length-1;
    while(lo<hi){const mid=(lo+hi)>>1;if(sampleTime(mid)<at)lo=mid+1;else hi=mid;}
    if (stacked) {
      let left=0, right=starts.length;
      while (left<right) {
        const mid=(left+right)>>1;
        if (starts[mid]<=at) left=mid+1; else right=mid;
      }
      if (!left || at > (bucketEnd ?? reportedEnd)) return null;
      lo=left-1;
    }
    const bucketIndex=!stacked && lo && at-sampleTime(lo-1)<sampleTime(lo)-at ? lo-1 : lo;
    const ranked=rows.filter(r=>visible(group(r))).flatMap(r=>{
      let i=bucketIndex;
      if(r.times?.length) {
        if(r.comparison && at > r.times.at(-1)!) return [];
        let left=0,right=r.times.length-1;
        while(left<right) {const mid=(left+right)>>1;if(r.times[mid]<at)left=mid+1;else right=mid;}
        i=left && !(r.comparison && r.unit==="errors") && at-r.times[left-1]<r.times[left]-at ? left-1 : left;
      }
      const time=stacked ? starts[i] : r.times?.[i] ?? times[i];
      const value=r.values[i];
      if (value == null) return [];
      const height = stacked ? (stack.offsets.get(r.name)?.[i] ?? 0)+value/2 : plottedByName?.get(r.name)?.[i] ?? value;
      return [{name:r.name, time, value, unit:r.unit, comparison:r.comparison, distance:Math.abs(untrack(() => y(height,r.unit))-py)}];
    }).sort((a,b)=>b.value-a.value);
    if(!ranked.length) return null;
    const closest=ranked.reduce((a,b)=>a.distance<=b.distance?a:b);
    const shown=ranked.slice(0,10);
    if(!shown.includes(closest)) shown.push(closest);
    const sums: number[] = [];
    if(lineStack) for(const item of ranked) {
      const side=item.comparison?.side ?? 0;
      sums[side]=(sums[side] ?? 0)+item.value;
    }
    return {shown,closest,sums,at:closest.comparison ? at : closest.time,last:!stacked && !closest.comparison && closest.time===times.at(-1)};
  }
  const localCursor = $derived.by(() => {
    if (!pointer || !times.length || !rows.length || right <= left || bottom <= top) return null;
    const time = hovered ? (hovered.last ? endpoint.current.time : hovered.at)
      : range[0] + (pointer.x-left) / (right-left) * (range[1]-range[0]);
    return {time, heightFraction: Math.max(0, Math.min(1, (bottom-pointer.y)/(bottom-top)))};
  });
  $effect(() => {
    const position = localCursor;
    if (!$sharedCrosshair || !position) return;
    chartCursor.set(position);
    return () => chartCursor.update(current => current === position ? null : current);
  });
  const cursor = $derived(localCursor ?? ($sharedCrosshair ? $chartCursor : null));
  let tipWidth=$state(0),tipHeight=$state(0);
  function showTip(el: HTMLElement) {
    const svg = el.parentElement?.querySelector("svg");
    const clear = () => { pointer = null; };
    const checkTarget = (e: PointerEvent) => { if (!svg?.contains(e.target as Node)) clear(); };
    el.showPopover();
    // Also dismiss on scrolling, loss of focus, or a move delivered outside the SVG.
    window.addEventListener("pointermove", checkTarget, true);
    window.addEventListener("scroll", clear, true);
    window.addEventListener("blur", clear);
    return { destroy() {
      window.removeEventListener("pointermove", checkTarget, true);
      window.removeEventListener("scroll", clear, true);
      window.removeEventListener("blur", clear);
      el.hidePopover();
    }};
  }
  function path(s:Series) {
    let start = true, d = "";
    s.values.forEach((v,i) => {
      if (!s.times && i === s.values.length-1) return;
      if (v === null) { if (!s.connectSamples) start = true; return; }
      const x = measuredX(s.times?.[i] ?? times[i]).toFixed(2);
      if (!start && s.comparison && s.unit === "VU") d += "H" + x + "V" + v;
      else d += (start ? "M" : "L") + x + " " + v;
      start = false;
    });
    return d;
  }
</script>

<svelte:window onkeydown={shortcut} />
{#snippet axisValue(label:string, center:number, baseline:number)}
  {@const boxWidth = labelWidth(label) + 8}
  {@const boxX = Math.max(0,Math.min(width-boxWidth,center-boxWidth/2))}
  <rect x={boxX} y={baseline-12} width={boxWidth} height="17" rx="3"/>
  <text x={boxX+boxWidth/2} y={baseline} text-anchor="middle">{label}</text>
{/snippet}
{#snippet sortHeader(key:SortKey, label:string, side = 0, sideLabel = "", short = label)}
  {@const active = sort.key === key && sort.side === side}
  <th scope="col" aria-sort={active ? sort.ascending ? "ascending" : "descending" : undefined}>
    <button class="sort-header" title={compactLegend && short !== label ? label : undefined} aria-label={compactLegend && short !== label ? label+(sideLabel ? " "+sideLabel : "") : undefined} onclick={()=>sortBy(key,side)}>{compactLegend ? short : label}{#if active}<span aria-hidden="true">{sort.ascending ? " ↑" : " ↓"}</span>{/if}{#if sideLabel}<br/>{sideLabel}{/if}</button>
  </th>
{/snippet}
{#snippet chart()}
  <!-- svelte-ignore a11y_figcaption_parent (both render sites are figure elements) -->
  <figcaption><span>{title}{resolution ? " · "+resolution : ""}{#if pending}<small class="pending" role="status"><i aria-hidden="true"></i>{pending}</small>{/if}</span>
    {#if stackable}
      <label title="Add visible lines within each run. Legends show individual values."><input type="checkbox" bind:checked={stackLines}/> Stack</label>
    {/if}
    {#if isThroughput}
      <Dropdown aria-label="Network throughput unit" value={bitsPerSecond ? "bits" : "bytes"}
        onchange={value => bitsPerSecond = value === "bits"}
        options={[{value:"bytes", label:"Bytes/sec"}, {value:"bits", label:"Bits/sec"}]} />
    {/if}
    {#if cpuCounts}
      <label title={canNormalize ? "Cumulative uses 100% per logical CPU. Total uses 100% for all logical CPUs combined." : "CPU count unavailable for this run"}>
        <input type="checkbox" checked={totalCpu && canNormalize} disabled={!canNormalize} onchange={event => totalCpu = event.currentTarget.checked}/> % of total CPUs
      </label>
    {/if}
    {#if expanded && onTimeChange}<ChartClock {absolute} onChange={onTimeChange}/>{/if}{#if zoom}<button class="zoom-all" onclick={()=>onZoomAll(zoom!)} title="Apply this time range to all graphs{comparisonDigits ? "" : " and result tables"}">Zoom All</button>{/if}<button class="expand" bind:this={expandButton} aria-label={(expanded?"Close ":"Enlarge ")+title} title="Double-click or press V" onclick={()=>expanded ? closeLarge() : expanded=true}>{expanded?"Close":"⛶"}</button></figcaption>
  {#if note}<p class="note dim">{note}</p>{/if}
  {#if times.length && rows.length}
    <div class="plot" bind:clientWidth={plotWidth} bind:clientHeight={plotHeight}>
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (Cmd/Ctrl-click is a pointer shortcut; pins and the chart's own controls are keyboard reachable) -->
    <svg use:dragTime={{left,right,top,bottom,range,select:onZoom}} onpointermove={hover} onpointerdown={()=>pointer=null} onclick={annotate} onpointercancel={()=>pointer=null} onpointerleave={()=>pointer=null} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={title + " by elapsed time"}>
      {#each axes as {unit, scale},i (unit)}
        {@const labelX = i ? width - labelInset : labelInset}
        <text x={labelX} y={axisMidpoint} transform={`rotate(${i ? 90 : -90} ${labelX} ${axisMidpoint})`} text-anchor="middle" dominant-baseline="central">{unitLabel(unit)}</text>
        <!-- Test the animated tick position directly. An SVG clip shared by both
             axes can hide the right labels when WebKit resizes the plot. -->
        {#each scale.current.ticks as {value, opacity} (value)}
          {@const tickY = y(value,unit)}
          {#if tickY >= top - 0.5 && tickY <= bottom + 0.5}
            {#if !i}<line x1={left} x2={right} y1={tickY} y2={tickY} {opacity}/>{/if}
            <text x={i ? right + tickGap : left - tickGap} y={tickY+3} text-anchor={i ? "start" : "end"} {opacity}>{metric(value,unit)}</text>
          {/if}
        {/each}
      {/each}
      {#each ticks as t}
        {@const half = labelWidth(t.label) / 2}
        {#if t.seconds <= range[1]}<text x={Math.max(half, Math.min(width - half, x(t.seconds)))} y={bottom + 17} text-anchor="middle">{t.label}</text>{/if}
      {/each}
      <defs><clipPath id={clip}><rect x={left} y={top-2} width={right-left} height={bottom-top+4}/></clipPath><clipPath id={clip+"-pins"}><rect x={left-9} y="0" width={right-left+18} height={bottom+2}/></clipPath></defs>
      <g clip-path={"url(#"+clip+")"}>
      <g transform={`translate(${left} 0) scale(${historyScale} 1)`}>
      {#each plotRows as row (row.name)}
        {#if visible(group(row))}
          <g transform={`translate(0 ${bottom}) scale(1 ${-pixelsPerUnit(row.unit)})`}>
          {#if row.unit==="errors" && row.comparison && row.times}
            {#each row.values as value,i}
              {#if value != null && value > 0}
                {@const from = measuredX(row.comparison.starts[i])}
                {@const half = (measuredX(row.times[i]) - from) / 2}
                <rect x={from + half * (row.comparison.side + .06)} y="0" width={half * .88} height={value} fill={row.color}/>
              {/if}
            {/each}
          {:else if row.unit==="errors"}
            {#each row.values as value,i}
              {@const to=measuredX(starts[i+1] ?? bucketEnd ?? reportedEnd)}
              {@const from=measuredX(starts[i])}
              {#if value!=null && value>0 && (stacked || i < times.length-1)}<rect x={from+0.5} y={stack.offsets.get(row.name)?.[i] ?? 0} width={Math.max(.6,to-from-1)} height={value} fill={row.color}/>{/if}
            {/each}
          {:else}
          <path d={path(row)} fill="none" stroke={row.color} stroke-width="1.6" stroke-dasharray={row.comparison?.side === 1 ? "5 4" : undefined} vector-effect="non-scaling-stroke" stroke-linecap="round"/>
          {/if}
          </g>
        {/if}
      {/each}
      </g>
      {#each plotRows as row (row.name)}
        {#if row.unit !== "errors" && visible(group(row))}
          {#each isolatedPoints(row, times) as point}
            <circle cx={x(point.time)} cy={y(point.value,row.unit)} r="2.8" fill={row.color}/>
          {/each}
        {/if}
        {@const last = endpoint.current.values.get(row.name)}
        {@const prior = row.values.at(-2)}
        {@const before = times.at(-2)}
        {@const cx = x(endpoint.current.time)}
        {#if !stacked && visible(group(row)) && !row.times && last != null}
          {#if row.unit === "errors"}
            {@const from = x(starts.at(-1) ?? 0)}
            {#if row.last && row.last > 0}<rect x={from+.5} y={y(row.last,row.unit)} width={Math.max(.6,x(bucketEnd ?? reportedEnd)-from-1)} height={bottom-y(row.last,row.unit)} fill={row.color}/>{/if}
          {:else}
            {#if before != null && prior != null}
              <line x1={x(before)} y1={y(prior,row.unit)} x2={cx} y2={y(last,row.unit)} style:stroke={row.color} stroke-width="1.6"/>
            {/if}
            <circle cx={cx} cy={y(last,row.unit)} r="2.8" fill={row.color}/>
          {/if}
        {/if}
      {/each}
      </g>
      <g clip-path={"url(#"+clip+"-pins)"}>
      {#each pins as {a,n,t,unit} (a.id)}
        <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role (SVG group acting as the pin's button) -->
        <g class="pin" role="button" tabindex="0" aria-label={"Note: "+a.text} transform={`translate(${x(t)} ${y(a.value,unit)})`}
          onpointerdown={e=>{e.stopPropagation();pointer=null;}} onpointermove={e=>{e.stopPropagation();pointer=null;}}
          onpointerenter={e=>showPin(e,a)} onpointerleave={()=>pinTip=null} onfocus={e=>showPin(e,a)} onblur={()=>pinTip=null}
          onclick={e=>openPin(e,a)} ondblclick={e=>e.stopPropagation()}
          onkeydown={e=>{if(e.key==="Enter"||e.key===" "){e.preventDefault();openPin(e,a);}}}>
          <path d="M0 0C-2.6-4.6-8-8.4-8-14.5a8 8 0 1 1 16 0C8-8.4 2.6-4.6 0 0Z"/>
          <text y="-14.5" text-anchor="middle" dominant-baseline="central">{n}</text>
        </g>
      {/each}
      </g>
      {#if cursor && cursor.time >= range[0] && cursor.time <= range[1]}
        {@const cx = x(cursor.time)}
        {@const cy = bottom - cursor.heightFraction*(bottom-top)}
        <g class="crosshair" pointer-events="none" aria-hidden="true">
          <line x1={cx} x2={cx} y1={top} y2={bottom}/>
          <line x1={left} x2={right} y1={cy} y2={cy}/>
          {#each axes as {unit,scale},i}
            {@const label = metric(cursor.heightFraction*4*scale.current.step,unit)}
            {@const half = (labelWidth(label)+8)/2}
            {@render axisValue(label,i ? right+half+1 : left-half-1,cy+4)}
          {/each}
          {@render axisValue(timeLabel(cursor.time,startMs,absolute,range[1]-range[0]<4),cx,bottom+17)}
        </g>
      {/if}
    </svg>
    {#if hovered && pointer}<aside popover="manual" use:showTip bind:offsetWidth={tipWidth} bind:offsetHeight={tipHeight}
      style:left={Math.max(4,Math.min(pointer.cx+12,innerWidth-tipWidth-6))+"px"}
      style:top={(pointer.cy+tipHeight+18<innerHeight ? pointer.cy+14 : Math.max(4,pointer.cy-tipHeight-12))+"px"}>
      <small>{timeLabel(hovered.at,startMs,absolute,!!hovered.closest.comparison && range[1]-range[0]<4)}</small>
      {#each hovered.shown as item}<div class:closest={item===hovered.closest}><span>{item.name}</span><span>{formatChartMetric(item.value,item.unit,item.comparison ? comparisonDigits?.[item.comparison.side] ?? timingDecimals : timingDecimals)} {unitLabel(item.unit)}</span></div>{/each}
      {#each hovered.sums as sum,i}
        {#if sum != null}<div class="stack-total"><span>{comparing ? (i ? "B · Total" : "A · Total") : "Total"}</span><span>{metric(sum,units[0])} {unitLabel(units[0])}</span></div>{/if}
      {/each}
      {#if onAnnotate}<small class="hint">{mac ? "⌘" : "Ctrl"}-click to add a note</small>{/if}
    </aside>{/if}
    {#if pinTip && pinTipPin && !editing}{@const pin=pinTipPin}<aside class="pin-tip" popover="manual" use:popup bind:offsetWidth={pinTipWidth} bind:offsetHeight={pinTipHeight}
      style:left={Math.max(4,Math.min(pinTip.cx+6,innerWidth-pinTipWidth-6))+"px"}
      style:top={(pinTip.cy+pinTipHeight+10<innerHeight ? pinTip.cy+6 : Math.max(4,pinTip.cy-pinTipHeight-24))+"px"}>
      <p>{pin.a.text}</p>
      <small>{metric(pin.a.value,pin.unit)} {unitLabel(pin.unit)} · {timeLabel(pin.t,startMs,absolute,range[1]-range[0]<4)}{pin.a.createdBy ? " · "+pin.a.createdBy : ""}</small>
    </aside>{/if}
    {#if editing}<form class="annot-editor" popover="manual" use:noteEditor onsubmit={saveNote} bind:offsetWidth={editorWidth} bind:offsetHeight={editorHeight}
      style:left={Math.max(4,Math.min(editing.cx+10,innerWidth-editorWidth-6))+"px"}
      style:top={(editing.cy+editorHeight+16<innerHeight ? editing.cy+10 : Math.max(4,editing.cy-editorHeight-10))+"px"}>
      <textarea bind:value={draft} rows="3" placeholder="Note" aria-label="Note" onkeydown={noteKey} disabled={saving}></textarea>
      {#if noteError}<p class="bad" role="alert">{noteError}</p>{/if}
      <div class="actions">
        {#if editing.id && onDeleteAnnotation}<button type="button" onclick={deleteNote} disabled={saving}>Delete</button>{/if}
        <button type="button" onclick={()=>editing=null} disabled={saving}>Cancel</button>
        <button type="submit" class="primary" disabled={saving || !draft.trim()}>Save</button>
      </div>
    </form>{/if}</div>
    {#if pairs.size}
    <div class="legend"><table><thead><tr>{@render sortHeader("name",legendLabel)}
      {#each stats as stat}{#each ["A","B"] as label,side}{@render sortHeader(stat,statNames[stat]+" ("+unitLabel(units[0])+")",side,label,statNames[stat])}{/each}{/each}
    </tr></thead><tbody>
      {#each sortedPairs as [name,pair] (name)}
        <tr class:muted={!visible(name)}><td><button class="series" aria-pressed={visible(name)}
          title={((pair[0] ?? pair[1])?.displayName ? name+" · " : "")+((pair[0] ?? pair[1])?.description ? (pair[0] ?? pair[1])!.description+" · " : "")+"Click to isolate. Shift-click to toggle. Double-click to show all."}
          onclick={e=>select(name,e.shiftKey)} ondblclick={()=>choose(null)}>
          <i style:--series-color={(pair[0] ?? pair[1])?.color}></i><span class="metric-label">{(pair[0] ?? pair[1])?.displayName ?? name}</span>
        </button></td>
        {#each stats as stat}{#each [0,1] as side}<td>{formatChartMetric(pair[side]?.[stat],units[0],comparisonDigits?.[side] ?? timingDecimals)}</td>{/each}{/each}</tr>
      {/each}
    </tbody>
    {#if totals}<tfoot><tr><td>Total</td>
      {#each ["mean","max"] as stat}{#each totals as total}<td>{metric(stat==="mean"?total.mean:total.max,units[0])}</td>{/each}{/each}
    </tr></tfoot>{/if}
    </table></div>
    {:else}
    <div class="legend"><table><thead><tr>{@render sortHeader("name",legendLabel)}{#each stats as stat}{@render sortHeader(stat,statHeader(stat),0,"",statNames[stat])}{/each}</tr></thead><tbody>
      {#each sortedRows as row (row.name)}
        <!-- svelte-ignore a11y_click_events_have_key_events (the series button handles keyboard activation) -->
        <tr ondblclick={()=>choose(null)} class:muted={!visible(group(row))} onclick={e=>select(row.name,e.shiftKey)}>
          <td><button class="series" aria-pressed={visible(group(row))} title={row.name+(row.description ? " · "+row.description : "")+" · Click to isolate. Shift-click to toggle. Double-click to show all."} aria-label={row.name} onkeydown={e=>{
            if(e.shiftKey && (e.key==="Enter" || e.key===" ")) { e.preventDefault();select(row.name,true); }
          }}><i class:dashed={row.comparison?.side === 1 && row.unit !== "errors"} style:--series-color={row.color}></i><span class="metric-label">{row.displayName ?? row.name}</span>{#if units.length>1}<small>({unitLabel(row.unit)})</small>{/if}</button></td>
          {#if showMin}<td>{row.unit === "errors" ? "" : metric(row.min,row.unit)}</td>{/if}
          {#if showAvg}<td>{row.unit === "errors" ? "" : metric(row.mean,row.unit)}</td>{/if}
          {#if showMax}<td>{row.unit === "errors" ? "" : metric(row.max,row.unit)}</td>{/if}
          {#if showTotal}<td>{row.unit === "errors" ? metric(row.total,row.unit) : ""}</td>{/if}
        </tr>
      {/each}
    </tbody>
    {#if totals}<tfoot><tr><td>Total</td><td>{metric(totals[0].mean,units[0])}</td><td>{metric(totals[0].max,units[0])}</td></tr></tfoot>{/if}
    </table></div>
    {/if}
  {:else}<div class="empty-plot"><span class="dim">{loading ? "Loading chart…" : stacked ? "No errors in this period" : running ? "Waiting for samples…" : "No samples"}</span></div>{/if}
{/snippet}
<figure bind:this={card} ondblclick={doubleClick}>
  {#if !expanded}{@render chart()}{/if}
</figure>
{#if expanded}
  <dialog aria-label={title} use:openLarge oncancel={dialogCancel}><figure ondblclick={doubleClick}>{@render chart()}</figure></dialog>
{/if}
<style>
  .crosshair line{stroke:var(--accent);stroke-dasharray:4 3}
  .crosshair rect{fill:var(--panel)}
  .crosshair text{fill:var(--text)}
  /* The plot keeps a 580:184 shape from its width (the padding) and is at least 126px tall. No
     aspect-ratio here: with one, the min-height becomes a 397px minimum width through the ratio,
     and in narrow grid cells the chart then runs into the next panel. */
  .plot{position:relative;min-height:126px}
  .plot::before{content:"";display:block;padding-top:calc(184 / 580 * 100%)}
  .plot>svg{position:absolute;top:0;left:0}
  .empty-plot{padding:8px 0 2px;font-size:12px}
  .note{margin:4px 0 0;font-size:11px}
  figure:has(.empty-plot){align-self:start}
  aside{position:fixed;inset:auto;margin:0;pointer-events:none;max-width:min(480px,85vw);padding:6px 9px;background:color-mix(in srgb,var(--panel) 88%,transparent);color:var(--text);border:1px solid var(--line);border-radius:5px;font-size:11px}
  aside div{display:flex;justify-content:space-between;gap:12px}aside div span:first-child{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}aside div span:last-child{white-space:nowrap;font-variant-numeric:tabular-nums}aside .closest{font-weight:750;color:var(--accent)}
  tfoot td,.stack-total{font-weight:650;border-top:1px solid var(--line)}
  aside small.hint{display:block;margin-top:3px;color:var(--dim)}
  .pin{cursor:pointer;outline:none}
  .pin path{fill:#e91e63;stroke:#c2185b;stroke-width:1}
  .pin text{fill:#fff;font-size:9.5px;font-weight:700;pointer-events:none}
  .pin:hover path,.pin:focus-visible path{stroke:var(--text);stroke-width:1.5}
  .pin-tip{max-width:min(320px,85vw)}.pin-tip p{margin:0 0 2px;white-space:pre-wrap;overflow-wrap:anywhere}.pin-tip small{color:var(--dim)}
  .annot-editor{position:fixed;inset:auto;margin:0;z-index:1000;width:min(300px,85vw);padding:8px;display:grid;gap:6px;color:var(--text);background:var(--panel);border:1px solid var(--line);border-radius:8px;box-shadow:0 10px 32px #0008,0 1px 3px #0004;font-size:12px}
  .annot-editor textarea{width:100%;box-sizing:border-box;resize:vertical;min-height:3.5em;font:inherit}
  .annot-editor p{margin:0}.annot-editor .bad{color:var(--bad)}
  .annot-editor .actions{display:flex;align-items:center;gap:6px;justify-content:flex-end}
  figcaption{display:flex;justify-content:space-between;align-items:center}
  /* Controls wrap under the title rather than out of a narrow panel. */
  figcaption{gap:6px;flex-wrap:wrap}figcaption>span{flex:1 1 8ch;min-width:0;overflow-wrap:anywhere}.zoom-all{margin-right:5px}
  .expand{padding:2px 6px;background:transparent;color:var(--dim)}
  dialog{width:min(92vw,1600px);max-height:92vh;padding:0;background:var(--bg);color:var(--text);border:1px solid var(--line);border-radius:8px}
  dialog::backdrop{background:#0008}
  dialog .plot{height:min(65vh, 550px)}
  dialog .plot::before{content:none}
  dialog .legend{max-height:24vh}
  .sort-header{width:100%;padding:0;min-height:0;border:0;background:transparent;color:inherit;font:inherit;text-align:inherit;cursor:pointer}
  tr.muted{opacity:.5}
  tbody tr{cursor:pointer;user-select:none}

  figure{margin:0;min-width:0;border:1px solid var(--line);border-radius:6px;padding:10px;background:var(--bg)}
  .pending{margin-left:8px;font-weight:normal;color:var(--dim);white-space:nowrap}.pending i{display:inline-block;width:8px;height:8px;margin-right:5px;border:1.5px solid var(--line);border-top-color:var(--accent);border-radius:50%;vertical-align:-1px;animation:pending-spin .8s linear infinite}@keyframes pending-spin{to{transform:rotate(360deg)}}@media(prefers-reduced-motion:reduce){.pending i{animation:none;border-color:var(--accent)}}
  figcaption{font-weight:600;font-size:12px}svg{touch-action:none;user-select:none;width:100%;height:100%;display:block}svg text{fill:var(--dim);font:11px var(--mono)}line{stroke:var(--line);vector-effect:non-scaling-stroke}
  .legend{max-height:150px;overflow:auto}table{width:100%;border-collapse:collapse;font-size:11px}td,th{text-align:right;padding:1px 5px;line-height:1.2;font-variant-numeric:tabular-nums}th{color:var(--dim);position:sticky;top:0;z-index:1;background:var(--raised)}td:not(:first-child){font-family:var(--mono)}td:not(:first-child),th:not(:first-child){width:1%;min-width:5ch;white-space:nowrap}td:first-child,th:first-child{text-align:left;width:100%;max-width:0;min-width:6ch}td:first-child{overflow:hidden}th:first-child .sort-header{display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .metric-label{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.series small{flex:0 100 auto;min-width:0;overflow:hidden;white-space:nowrap}
  .series{max-width:100%;min-height:0;padding:0;line-height:1.2;font:inherit;background:transparent;border:0;color:inherit;display:flex;align-items:center;gap:5px}.series[aria-pressed="true"]{color:var(--accent)}i{width:12px;flex:none;border-top:3px solid var(--series-color)}i.dashed{border-top-style:dashed}
</style>
