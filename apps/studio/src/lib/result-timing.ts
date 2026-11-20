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
export type WaterfallGroup = { id: string; flow: string; flowOrder?:number; flowStart?: boolean; name: string; requests: Sample[]; transaction?: Sample; start: number; span: number; timed: boolean };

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
  private groups: WaterfallGroup[] = [];

  sync(samples: (Sample | { flow: string })[]): WaterfallGroup[] {
    // Another list, or one that lost items, is another run.
    if (samples !== this.source || samples.length < this.count) {
      this.source = samples; this.count = 0; this.flow = ''; this.flowIndex = 0; this.order.clear(); this.ordered = [];
      this.active.clear(); this.groups = [];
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
      let index = this.active.get(key);
      if (index === undefined) {
        index = groups.length;
        groups.push({ id: `${key}:${index}`, flow: item.flowName ?? this.flow, flowStart: !this.order.has(flowKey), flowOrder: this.order.get(flowKey) ?? this.order.size, name: item.kind === 'transaction' ? item.name : item.transaction ?? (item.kind === 'custom' ? 'Custom samples' : 'Requests'), requests: [], start: 0, span: 1, timed: true });
        if (!this.order.has(flowKey)) this.order.set(flowKey,this.order.size);
        this.active.set(key, index);
        touched.add(index);
      } else if (!touched.has(index)) {
        groups[index] = { ...groups[index], requests: groups[index].requests.slice() };
        touched.add(index);
      }
      const group = groups[index];
      if (item.kind === 'transaction') { group.transaction = item; this.active.delete(key); }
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
