export type TagBreakdown = {
  keys: string[];
  cardinality: Record<string, number>;
  sets: (string | null)[][];
  buckets: [number, number, number, number, number | null][];
  intervalSeconds: number;
  warning?: string;
};
export function mountTagExplorer(root: HTMLElement, runs: (TagBreakdown | undefined)[]): void;
