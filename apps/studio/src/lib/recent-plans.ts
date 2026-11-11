// Store only names and paths, never plan contents or credentials.
export type RecentPlan = { path: string; name: string };
const key = "bt-recent-plans";

export function readRecentPlans(): RecentPlan[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(key) ?? "[]");
    if (!Array.isArray(saved)) return [];
    const seen = new Set<string>();
    return saved.filter((item): item is RecentPlan => {
      if (!item || typeof item.path !== "string" || !item.path.trim() || typeof item.name !== "string" || seen.has(item.path)) return false;
      seen.add(item.path);
      return true;
    }).slice(0, 10);
  } catch { return []; }
}

export function storeRecentPlans(plans: RecentPlan[]): void {
  // A full or unavailable storage area must never prevent opening a plan.
  try { localStorage.setItem(key, JSON.stringify(plans.slice(0, 10))); } catch {}
}
