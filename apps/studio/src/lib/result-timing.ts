import type { Sample } from './backend';

export type Phase = { key: string; label: string; ms: number; color: string };
export function phases(sample: Sample): Phase[] {
  const s = sample.responseStats;
  if (!s) return [{ key: 'total', label: sample.kind === 'transaction' ? 'Transaction' : 'Response', ms: sample.ms, color: '#64748b' }];
  return [
    ['prior', 'Earlier exchanges', s.priorMs ?? 0, '#94a3b8'],
    ['dns', 'DNS', s.dnsMs ?? 0, '#a78bfa'],
    ['connect', 'Connection', s.connectionMs ?? 0, '#f59e0b'],
    ['tls', 'TLS', s.sslMs ?? 0, '#ec4899'],
    ['gap', 'Setup gaps', s.gapMs ?? 0, '#64748b'],
    ['wait', 'Send / wait', s.waitMs ?? Math.max(0, s.ttfbMs - (s.dnsMs ?? 0) - (s.connectionMs ?? 0) - (s.sslMs ?? 0) - (s.gapMs ?? 0)), '#38bdf8'],
    ['receive', 'Receive', s.receiveMs, '#34d399'],
  ].map(([key, label, ms, color]) => ({ key: String(key), label: String(label), ms: Math.max(0, Number(ms)), color: String(color) })).filter(p => p.ms > 0);
}

/** The requests of one transaction (or the requests outside any) on a shared time axis.
 * `flowStart` marks the first group of a flow. */
export type WaterfallGroup = { id: string; flow: string; /** The engine's id of the flow, when its results carry it. */ flowId?: string; flowOrder?:number; flowStart?: boolean; name: string; transactionId?: string; requests: Sample[]; transaction?: Sample; start: number; span: number; timed: boolean };

/** Orders a group's requests and works out its time axis. */
function settle(group: WaterfallGroup) {
  group.requests.sort((a, b) => (a.startMs ?? 0) - (b.startMs ?? 0));
  group.timed = group.requests.every(r => r.startMs != null);
  const starts = group.requests.map(r => r.startMs ?? 0);
  // The engine sends the transaction origin on each request, so the live
  // waterfall keeps its true origin before the transaction completes.
  group.start = group.transaction?.startMs
    ?? group.requests.find(r => r.transactionStartMs != null)?.transactionStartMs
    ?? starts.reduce((min, value) => Math.min(min, value), starts[0] ?? 0);
  const end = group.requests.reduce((max, r) => Math.max(max, (r.startMs ?? 0) + r.ms),
    group.transaction?.startMs != null ? group.transaction.startMs + group.transaction.ms : group.start);
  group.span = Math.max(1, end - group.start);
}

/** Groups a growing list of results. Each `sync` reads only the items added since the one
 * before, and gives a list in which the groups that did not change are the same objects: a
 * list drawn from it redraws only the groups that got a result. With nothing new it gives
 * the same list back. */
export class WaterfallBuilder {
  private source: unknown = null;
  private count = 0;
  private flow = '';
  private flowIndex = 0;
  private order = new Map<string, number>();
  private ordered: WaterfallGroup[] = [];
  private active = new Map<string, number>();
  /** Transactions whose own result came, by transaction id: a browser request that finishes
   * after its transaction still goes in its group. */
  private ended = new Map<string, number>();
  private groups: WaterfallGroup[] = [];

  sync(samples: (Sample | { flow: string })[]): WaterfallGroup[] {
    // Another list, or one that lost items, is another run.
    if (samples !== this.source || samples.length < this.count) {
      this.source = samples; this.count = 0; this.flow = ''; this.flowIndex = 0; this.order.clear(); this.ordered = [];
      this.active.clear(); this.ended.clear(); this.groups = [];
    }
    const length = samples.length;
    if (length === this.count) return this.ordered;
    const groups = this.groups.slice();
    const touched = new Set<number>();
    for (let i = this.count; i < length; i++) {
      const item = samples[i];
      if ('flow' in item) { this.flow = item.flow; this.flowIndex++; continue; }
      const flowKey = item.flowId ?? String(this.flowIndex);
      const key = `${flowKey}:${item.transactionId ?? item.transaction ?? (item.kind === 'transaction' ? item.name : item.kind === 'custom' ? 'ungrouped-custom' : 'ungrouped')}`;
      let index = this.active.get(key) ?? (item.kind !== 'transaction' && item.transactionId != null ? this.ended.get(key) : undefined);
      if (index === undefined) {
        index = groups.length;
        groups.push({ id: `${key}:${index}`, flow: item.flowName ?? this.flow, flowId: item.flowId ?? undefined, flowStart: !this.order.has(flowKey), flowOrder: this.order.get(flowKey) ?? this.order.size, name: item.kind === 'transaction' ? item.name : item.transaction ?? (item.kind === 'custom' ? 'Custom samples' : 'Requests'), transactionId: item.transactionId ?? undefined, requests: [], start: 0, span: 1, timed: true });
        if (!this.order.has(flowKey)) this.order.set(flowKey,this.order.size);
        this.active.set(key, index);
        touched.add(index);
      } else if (!touched.has(index)) {
        groups[index] = { ...groups[index], requests: groups[index].requests.slice() };
        touched.add(index);
      }
      const group = groups[index];
      if (item.kind === 'transaction') {
        group.transaction = item; this.active.delete(key);
        if (item.transactionId != null) this.ended.set(key, index);
      }
      else group.requests.push(item);
    }
    this.count = length;
    for (const index of touched) settle(groups[index]);
    this.groups = groups;
    return this.ordered = groups.slice().sort((a,b)=>(a.flowOrder ?? 0)-(b.flowOrder ?? 0));
  }
}

export function waterfalls(samples: (Sample | { flow: string })[]): WaterfallGroup[] {
  return new WaterfallBuilder().sync(samples);
}

/** A page-load mark as the waterfall draws it; `value`: its time from the navigation's start
 * (a page metric's value), when known. */
export type Mark = { transactionId: string; name: string; startMs: number; value?: number };
/** The page metric that gives a mark's value. */
const METRIC_OF: Record<string, string> = { domContentLoaded: 'DOMContentLoaded', load: 'Load', FCP: 'FCP', LCP: 'LCP' };
export const MARKS: Record<string, { label: string; short: string; color: string }> = {
  domContentLoaded: { label: 'DOMContentLoaded', short: 'DCL', color: '#6366f1' },
  load: { label: 'Load', short: 'Load', color: '#ef4444' },
  FCP: { label: 'First contentful paint', short: 'FCP', color: '#10b981' },
  LCP: { label: 'Largest contentful paint', short: 'LCP', color: '#f59e0b' },
};
/** The marks of each transaction, by its id, in the order they came. */
export function marksByTransaction(marks: readonly Mark[]): Map<string, Mark[]> {
  const byId = new Map<string, Mark[]>();
  for (const mark of marks) {
    const list = byId.get(mark.transactionId);
    if (list) list.push(mark); else byId.set(mark.transactionId, [mark]);
  }
  return byId;
}
/** A group's marks on its time axis, in time order: milliseconds after its start, where in percent, and the
 * value from the navigation's start: the mark's own, else the page metric of that name in
 * `metrics` (the n-th of a name for its n-th mark, one per page load). */
export function groupMarks(group: WaterfallGroup, byTransaction: Map<string, Mark[]>, metrics: readonly { transactionId: string | null; name: string; value: number }[] = []): { name: string; label: string; short: string; color: string; ms: number; at: number; value?: number; title: string }[] {
  const marks = group.transactionId ? byTransaction.get(group.transactionId) : undefined;
  if (!marks || !group.timed) return [];
  const seen = new Map<string, number>();
  return marks.map((mark) => {
    const ms = Math.max(0, mark.startMs - group.start);
    const known = MARKS[mark.name] ?? { label: mark.name, short: mark.name, color: '#94a3b8' };
    const nth = seen.get(mark.name) ?? 0;
    seen.set(mark.name, nth + 1);
    const value = mark.value ?? metrics.filter((m) => m.transactionId === group.transactionId && m.name === METRIC_OF[mark.name])[nth]?.value;
    const shown = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(2)} s` : `${Math.round(n)} ms`);
    const title = value !== undefined ? `${known.label}: ${shown(value)} after the navigation started` : `${known.label} at +${shown(ms)}`;
    return { name: mark.name, label: known.label, short: known.short, color: known.color, ms, at: Math.min(100, (ms / Math.max(1, group.span)) * 100), value, title };
  }).sort((a, b) => a.ms - b.ms);
}

/** What an aborted browser request's mark and status say. */
export const ABORTED_TEXT = "Aborted: the page cancelled this request after its response arrived (or navigated away), so its body may be incomplete. Not a failure";

/** A byte count for the list's size column, as browsers' network panels write it: bytes up to
 * 999, then kB and MB (powers of 1000) with one decimal below 100. */
export function sizeText(bytes: number): string {
  if (!(bytes >= 0)) return '—';
  if (bytes < 1000) return `${Math.round(bytes)} B`;
  const [value, unit] = bytes < 1e6 ? [bytes / 1e3, 'kB'] : [bytes / 1e6, 'MB'];
  return `${value < 100 ? value.toFixed(1) : Math.round(value)} ${unit}`;
}

/** The size column's tooltip: what was received, and the body decoded when known. A row
 * without its size (one of a detached window from before sizes travelled) says so. */
export function sizeTitle(received: number | undefined, decoded: number | null | undefined): string {
  if (received == null) return 'Size not known';
  const body = decoded != null ? ` · body ${decoded.toLocaleString()} B decoded` : '';
  return `Received ${received.toLocaleString()} B (headers and body as transferred)${body}`;
}

const EVENT_STREAM = /^content-type:[ \t]*text\/event-stream[ \t]*(;|$)/im;
/** A browser request that opened a stream: a WebSocket's handshake, or an event stream (an
 * EventSource's, or a fetch's whose response is `text/event-stream`). Its time ends at its
 * response; what the stream carried came after it. A light row says so in `stream`. */
export function isStream(sample: { resourceType?: string | null; responseHeaders?: string | null; stream?: boolean }): boolean {
  if (sample.stream) return true;
  if (sample.resourceType === 'websocket' || sample.resourceType === 'eventsource') return true;
  return sample.resourceType != null && EVENT_STREAM.test(sample.responseHeaders ?? '');
}

/** A request's name in three parts, for a row that cuts it in the middle: its method, which
 * stays; the host and the start of the path, which give way first; and the last segment,
 * which stays readable as long as it can. A name that is no `METHOD path` is one part. */
export function splitName(name: string): [string, string, string] {
  const space = name.indexOf(' ');
  const method = space > 0 && /^[A-Z]+$/.test(name.slice(0, space)) ? name.slice(0, space + 1) : '';
  const rest = name.slice(method.length);
  const slash = rest.lastIndexOf('/');
  if (slash < 0 || slash === rest.length - 1 || rest.length - slash > 48) return [method, rest, ''];
  return [method, rest.slice(0, slash + 1), rest.slice(slash + 1)];
}
