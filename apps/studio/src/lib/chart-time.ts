import {timeStep,niceStep} from "./live-chart.ts";
import {formatTime,zoneOffset} from "./date-time.ts";

export type TimeRange = [number,number];
/** Refresh live tick labels at most ten times a second during startup and once a second thereafter. */
export function liveTickEnd(seconds:number) {
  const stepsPerSecond = seconds < 1 ? 10 : 1;
  return Math.ceil(seconds * stepsPerSecond) / stepsPerSecond;
}
/** Estimated width of a tick label in the charts' 11px monospace font. */
export const tickLabelWidth=(label:string)=>[...label].length*7;
const tickGap=12;
/** Time-axis ticks for `range`. With `width`, the plot's width in pixels, the step widens
 *  until neighbouring labels have room, so narrow charts show fewer ticks rather than
 *  overlapping ones. */
export function timeAxis(range:TimeRange, startMs:number, absolute:boolean, width=Infinity) {
  const [from,to]=range, span=to-from;
  let step=span<4 ? Math.max(.001,niceStep(span/6)) : timeStep(span);
  for(;;){
    const ticks=timeTicks(range,step,startMs,absolute);
    const widest=Math.max(0,...ticks.map(t=>tickLabelWidth(t.label)));
    if(ticks.length<=1 || !(span>0) || step*width/span>=widest+tickGap) return ticks;
    step=step<1 ? niceStep(step*1.001) : timeStep(step*6.001);
  }
}
function timeTicks([from,to]:TimeRange, step:number, startMs:number, absolute:boolean) {
  // Clock ticks fall on round times of the zone shown, also where it is half an hour off UTC.
  const offset=absolute ? startMs/1000+zoneOffset(startMs) : 0;
  const first=Math.ceil((offset+from)/step-1e-8);
  const ticks=[];
  for(let n=first;n*step<=offset+to+1e-7;n++){
    const seconds=n*step-offset;
    ticks.push({seconds,label:timeLabel(seconds,startMs,absolute,step<1)});
  }
  return ticks;
}
/** Whether a chart of `range` names moments to the millisecond: it shows only a few seconds, or
 *  the points it has (`times`) are closer together than a second. */
export function showsMilliseconds([from,to]:TimeRange, times:number[]) {
  if(to-from<4) return true;
  let first=-1,last=-1;
  for(let i=0;i<times.length && times[i]<=to;i++) if(times[i]>=from){if(first<0)first=i;last=i;}
  // Readings polled once a second are a little closer than that at times.
  return last>first && (times[last]-times[first])/(last-first)<.75;
}
export function timeLabel(seconds:number,startMs:number,absolute:boolean,fraction=false){
  if(absolute) return formatTime(startMs+Math.round(seconds*1000),fraction);
  const s=Math.max(0,fraction ? Math.round(seconds*1000)/1000 : Math.round(seconds));
  if(s<60) return s+"s";
  const minutes=Math.floor(s/60), rest=+(s-minutes*60).toFixed(3);
  return minutes+"m"+(rest?" "+rest+"s":"");
}

/** Select time and, optionally, value ranges in SVG coordinates, including letterboxing. */
export function dragTime(svg:SVGSVGElement, options:{left:number;right:number;top:number;bottom:number;range:TimeRange;select:(r:TimeRange)=>void; vertical?:{range:TimeRange;select:(r:TimeRange)=>void}}) {
  let start:number|null=null, startY=0, pointer:number|null=null;
  let domain:TimeRange=[0,1], vertical:TimeRange|undefined;
  const shade=document.createElementNS("http://www.w3.org/2000/svg","rect");
  shade.setAttribute("fill","var(--accent)");shade.setAttribute("opacity",".18");shade.setAttribute("pointer-events","none");
  const position=(e:PointerEvent)=>new DOMPoint(e.clientX,e.clientY).matrixTransform(svg.getScreenCTM()!.inverse());
  let releaseSelection:(()=>void)|undefined;
  function down(e:PointerEvent){
    // Cmd/Ctrl-click and a press on a control drawn in the chart (a note pin) are not drags.
    if(start!==null || e.button!==0 || e.metaKey || e.ctrlKey || (e.target as Element).closest?.("[role=button]")) return;
    const p=position(e);if(p.x<options.left || p.x>options.right || p.y<options.top || p.y>options.bottom)return;
    e.preventDefault();
    const preventSelection=(event:Event)=>event.preventDefault();
    document.addEventListener("selectstart",preventSelection);
    releaseSelection=()=>document.removeEventListener("selectstart",preventSelection);
    domain=options.range; vertical=options.vertical?.range; startY=p.y; start=p.x; pointer=e.pointerId;svg.setPointerCapture(pointer);svg.appendChild(shade);
    shade.setAttribute("y",String(options.top));shade.setAttribute("height",String(options.bottom-options.top));move(e);
  }
  const clamp=(x:number)=>Math.max(options.left,Math.min(options.right,x));
  function move(e:PointerEvent){
    if(start===null || pointer!==e.pointerId)return;
    e.preventDefault();
    const p=position(e), x=clamp(p.x), y=Math.max(options.top,Math.min(options.bottom,p.y));
    if(vertical) {
      const hasX=Math.abs(start-x)>=4, hasY=Math.abs(startY-y)>=4;
      shade.setAttribute("y",String(hasY ? Math.min(startY,y) : options.top));
      shade.setAttribute("height",String(hasY ? Math.abs(startY-y) : options.bottom-options.top));
      if(!hasX){shade.setAttribute("x",String(options.left));shade.setAttribute("width",String(options.right-options.left));return;}
    }
    shade.setAttribute("x",String(Math.min(start,x)));shade.setAttribute("width",String(Math.abs(start-x)));
  }
  function cancel(){releaseSelection?.();releaseSelection=undefined;shade.remove();start=null;pointer=null;}
  function up(e:PointerEvent){
    if(start===null || pointer!==e.pointerId)return;
    const p=position(e),x=clamp(p.x),a=start;cancel();
    if(vertical && options.vertical) {
      const y=Math.max(options.top,Math.min(options.bottom,p.y));
      if(Math.abs(y-startY)>=4) {
        const [lo,hi]=vertical;
        const value=(pixel:number)=>lo+(options.bottom-pixel)*(hi-lo)/(options.bottom-options.top);
        options.vertical.select([value(Math.max(y,startY)),value(Math.min(y,startY))]);
      }
    }
    if(Math.abs(a-x)<4)return;
    const [lo,hi]=domain, t=(v:number)=>lo+(v-options.left)*(hi-lo)/(options.right-options.left);
    options.select([t(Math.min(a,x)),t(Math.max(a,x))]);
  }
  svg.addEventListener("pointerdown",down);svg.addEventListener("pointermove",move);
  svg.addEventListener("pointerup",up);svg.addEventListener("lostpointercapture",cancel);
  return {update(next:typeof options){options=next;},destroy(){cancel();svg.removeEventListener("pointerdown",down);svg.removeEventListener("pointermove",move);svg.removeEventListener("pointerup",up);svg.removeEventListener("lostpointercapture",cancel);}};
}
