import {timeStep,niceStep} from "./live-chart.ts";

const clock=new Intl.DateTimeFormat(undefined,{hourCycle:"h23",hour:"2-digit",minute:"2-digit",second:"2-digit"});
const preciseClock=new Intl.DateTimeFormat(undefined,{hourCycle:"h23",hour:"2-digit",minute:"2-digit",second:"2-digit",fractionalSecondDigits:3});

export type TimeRange = [number,number];
/** Refresh live tick labels at most ten times a second during startup and once a second thereafter. */
export function liveTickEnd(seconds:number) {
  const stepsPerSecond = seconds < 1 ? 10 : 1;
  return Math.ceil(seconds * stepsPerSecond) / stepsPerSecond;
}
export function timeAxis(range:TimeRange, startMs:number, absolute:boolean) {
  const [from,to]=range, span=to-from;
  const step=span<4 ? Math.max(.001,niceStep(span/6)) : timeStep(span);
  const offset=absolute ? startMs/1000 : 0;
  const first=Math.ceil((offset+from)/step-1e-8);
  const ticks=[];
  for(let n=first;n*step<=offset+to+1e-7;n++){
    const seconds=n*step-offset;
    ticks.push({seconds,label:timeLabel(seconds,startMs,absolute,step<1)});
  }
  return ticks;
}
export function timeLabel(seconds:number,startMs:number,absolute:boolean,fraction=false){
  if(absolute) return (fraction ? preciseClock : clock).format(startMs+Math.round(seconds*1000));
  const s=Math.max(0,fraction ? Math.round(seconds*1000)/1000 : Math.round(seconds));
  if(s<60) return s+"s";
  const minutes=Math.floor(s/60), rest=+(s-minutes*60).toFixed(3);
  return minutes+"m"+(rest?" "+rest+"s":"");
}

/** Select a horizontal time range using the SVG's own coordinate system, including letterboxing. */
export function dragTime(svg:SVGSVGElement, options:{left:number;right:number;top:number;bottom:number;range:TimeRange;select:(r:TimeRange)=>void}) {
  let start:number|null=null, pointer:number|null=null;
  const shade=document.createElementNS("http://www.w3.org/2000/svg","rect");
  shade.setAttribute("fill","var(--accent)");shade.setAttribute("opacity",".18");shade.setAttribute("pointer-events","none");
  const position=(e:PointerEvent)=>new DOMPoint(e.clientX,e.clientY).matrixTransform(svg.getScreenCTM()!.inverse());
  let releaseSelection:(()=>void)|undefined;
  function down(e:PointerEvent){
    if(start!==null || e.button!==0) return;
    const p=position(e);if(p.x<options.left || p.x>options.right || p.y<options.top || p.y>options.bottom)return;
    e.preventDefault();
    const preventSelection=(event:Event)=>event.preventDefault();
    document.addEventListener("selectstart",preventSelection);
    releaseSelection=()=>document.removeEventListener("selectstart",preventSelection);
    start=p.x; pointer=e.pointerId;svg.setPointerCapture(pointer);svg.appendChild(shade);
    shade.setAttribute("y",String(options.top));shade.setAttribute("height",String(options.bottom-options.top));move(e);
  }
  const clamp=(x:number)=>Math.max(options.left,Math.min(options.right,x));
  function move(e:PointerEvent){
    if(start===null || pointer!==e.pointerId)return;
    e.preventDefault();
    const x=clamp(position(e).x);
    shade.setAttribute("x",String(Math.min(start,x)));shade.setAttribute("width",String(Math.abs(start-x)));
  }
  function cancel(){releaseSelection?.();releaseSelection=undefined;shade.remove();start=null;pointer=null;}
  function up(e:PointerEvent){
    if(start===null || pointer!==e.pointerId)return;
    const x=clamp(position(e).x),a=start;cancel();
    if(Math.abs(a-x)<4)return;
    const [lo,hi]=options.range, t=(v:number)=>lo+(v-options.left)*(hi-lo)/(options.right-options.left);
    options.select([t(Math.min(a,x)),t(Math.max(a,x))]);
  }
  svg.addEventListener("pointerdown",down);svg.addEventListener("pointermove",move);
  svg.addEventListener("pointerup",up);svg.addEventListener("lostpointercapture",cancel);
  return {update(next:typeof options){options=next;},destroy(){cancel();svg.removeEventListener("pointerdown",down);svg.removeEventListener("pointermove",move);svg.removeEventListener("pointerup",up);svg.removeEventListener("lostpointercapture",cancel);}};
}
