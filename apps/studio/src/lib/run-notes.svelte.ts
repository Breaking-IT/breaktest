import { untrack } from "svelte";
import { graphIdFor, noteKeys, toTimestamp } from "./annotation-graphs";
import type { Annotation, Backend, GraphAnnotations, HistoryEdit } from "./backend";

export type NewNote = {t:number; value:number; yAxisIndex:number; text:string};
type Source = {api:Backend; plan:string; id:string};

/** One stored run's graph notes, loaded whenever `source` names another run (null: none, read-only).
 *  `graphOf` names the stored graph of a Studio chart key (default: enterprise's graph id).
 *  An edit shows at once and then takes the stored state, also after a failure, which it rethrows.
 *  Create it while a component initialises: it reloads in an effect. */
export function runNotes(source:()=>Source|null, onError:(message:string)=>void, graphOf:(key:string)=>string = graphIdFor) {
  let graphs = $state.raw<GraphAnnotations>({});
  const same = (a:Source|null, b:Source|null) => !!a && !!b && a.api === b.api && a.plan === b.plan && a.id === b.id;
  async function load() {
    const from = source();
    if (!from) { graphs = {}; return; }
    try {
      const loaded = await from.api.resultAnnotations(from.plan, from.id);
      if (same(from, source())) graphs = loaded ?? {};
    } catch (error) { if (same(from, source())) onError(String(error)); }
  }
  $effect(() => { source(); graphs = {}; untrack(() => { onError(""); void load(); }); });
  const owner = (key:string, id:string) => noteKeys(key).find(k =>
    graphs[graphOf(k)]?.annotations.some(a => a.id === id));
  async function edit(key:string, change:(list:Annotation[])=>Annotation[], request:(id:string, graph:string)=>HistoryEdit) {
    const from = source();
    if (!from) throw new Error("Notes need a saved run");
    const graph = graphOf(key), previous = graphs[graph];
    graphs = {...graphs, [graph]:{comment:previous?.comment ?? "", authors:previous?.authors ?? [], annotations:change(previous?.annotations ?? [])}};
    try { await from.api.editResult(from.plan, request(from.id, graph)); }
    finally { await load(); }
  }
  return {
    get enabled() { return source() !== null; },
    for: (key:string):Annotation[] => noteKeys(key).flatMap(k => graphs[graphOf(k)]?.annotations ?? []),
    has: (key:string, id:string) => owner(key, id) !== undefined,
    /** `startMs` is the run start that the chart's seconds count from. On a chart of elapsed time
     *  (a comparison), `elapsed` also stores those seconds as the note's `xValue`. */
    add(key:string, startMs:number, n:NewNote, elapsed = false) {
      const annotation = {id:crypto.randomUUID(), text:n.text, timestamp:toTimestamp(startMs, n.t), value:n.value, yAxisIndex:n.yAxisIndex, ...(elapsed ? {xValue:n.t} : {})};
      return edit(key, list => [...list, annotation], (id, graph) => ({action:"addAnnotation", id, graph, annotation}));
    },
    update: (key:string, annotationId:string, text:string) =>
      edit(owner(key, annotationId) ?? key, list => list.map(a => a.id === annotationId ? {...a, text} : a), (id, graph) => ({action:"updateAnnotation", id, graph, annotationId, text})),
    remove: (key:string, annotationId:string) =>
      edit(owner(key, annotationId) ?? key, list => list.filter(a => a.id !== annotationId), (id, graph) => ({action:"deleteAnnotation", id, graph, annotationId})),
  };
}
