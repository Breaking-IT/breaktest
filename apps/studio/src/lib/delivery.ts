type Source = {
  lost?: boolean;
  settled?: boolean;
  delivery?: { queuedBytes: number; limitBytes: number };
};

// Terminal reports may still include the bytes abandoned by a failed writer.
// They cannot drain and must not keep the live backlog elevated.
export function deliveryStatus(items: Source[]) {
  let remaining = 0,
    queued = 0,
    highest = 0,
    reporting = 0;
  for (const item of items) {
    if (item.lost || item.settled) continue;
    remaining++;
    const d = item.delivery;
    if (!d || d.limitBytes <= 0) continue;
    reporting++;
    queued += d.queuedBytes;
    highest = Math.max(highest, d.queuedBytes / d.limitBytes);
  }
  return { remaining, queued, highest, reporting };
}
