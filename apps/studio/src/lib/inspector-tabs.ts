// The tabs of the details of a result (Results.svelte), and the one shown first.

export type InspectorTab = "request" | "response" | "messages" | "variables" | "metadata" | "screenshot" | "page" | "console";

/** What decides the tabs of the picked result. */
export type TabFacts = {
  /** The picked result is a transaction. */
  transaction: boolean;
  /** A browser transaction with a screenshot (a light row says so too). */
  shot: boolean;
  /** A browser transaction with something of its page: page metrics (FCP, LCP, …), page stats,
   * a long frame, or requests its block and ignore patterns kept out. */
  page: boolean;
  /** A browser transaction whose pages logged something. */
  console: boolean;
  /** A WebSocket handshake or event stream request with what it carried. */
  trail: boolean;
};

const REQUEST_TABS = ["request", "response", "variables", "metadata"] as const;
const STREAM_TABS = ["request", "response", "messages", "variables", "metadata"] as const;

/** The tabs in the order shown: Screenshot, Page, Console, Metadata, Variables for a browser
 * transaction that has any of the first three; a request has Request, Response (and Messages
 * when its socket or stream carried something), Variables and Metadata. A transaction with
 * none of the optional tabs has those of a request, as it always has. */
export function inspectorTabs(facts: TabFacts): readonly InspectorTab[] {
  if (!facts.transaction) return facts.trail ? STREAM_TABS : REQUEST_TABS;
  if (!facts.shot && !facts.page && !facts.console) return REQUEST_TABS;
  const tabs: InspectorTab[] = [];
  if (facts.shot) tabs.push("screenshot");
  if (facts.page) tabs.push("page");
  if (facts.console) tabs.push("console");
  tabs.push("metadata", "variables");
  return tabs;
}

/** The tab a transaction shows: the one chosen (when it has it), else the screenshot when it
 * has one, else the Metadata. */
export function transactionTab(tabs: readonly InspectorTab[], chosen: InspectorTab | null, shot: boolean): InspectorTab {
  const wanted = chosen ?? (shot ? "screenshot" : "metadata");
  return tabs.includes(wanted) ? wanted : "metadata";
}
