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

export type WaterfallGroup = { id: string; flow: string; name: string; requests: Sample[]; transaction?: Sample; start: number; span: number; timed: boolean };
export function waterfalls(samples: (Sample | { flow: string })[]): WaterfallGroup[] {
  const groups: WaterfallGroup[] = [];
  const active = new Map<string, WaterfallGroup>();
  let flow = '', flowIndex = 0;
  for (const item of samples) {
    if ('flow' in item) { flow = item.flow; flowIndex++; active.clear(); continue; }
    const key = `${flowIndex}:${item.transactionId ?? item.transaction ?? (item.kind === 'transaction' ? item.name : 'ungrouped')}`;
    let group = active.get(key);
    if (!group) {
      group = { id: `${key}:${groups.length}`, flow, name: item.kind === 'transaction' ? item.name : item.transaction ?? 'Requests', requests: [], start: 0, span: 1, timed: true };
      active.set(key, group); groups.push(group);
    }
    if (item.kind === 'transaction') { group.transaction = item; active.delete(key); }
    else group.requests.push(item);
  }
  for (const group of groups) {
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
  return groups;
}
