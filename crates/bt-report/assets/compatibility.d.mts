type Snapshot = { test?: string; metricsPrecision?: string; metadata?: object | null; scenario?: object | null };
export function comparisonWarnings(a: Snapshot, b: Snapshot): [string, string, string][];
