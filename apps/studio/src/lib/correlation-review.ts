// The correlation step of the HAR import wizard: proposals grouped for review, and the
// choice sent back to the importer.
import type { CorrelationChoice, CorrelationProposal } from "./backend";

export type ProposalGroup = { title: string; generic: boolean; items: CorrelationProposal[] };

/** A secret of a browser validation: the importer always reads it with `vu.secret()`, whatever is chosen. */
export const alwaysApplied = (proposal: CorrelationProposal): boolean => proposal.input === "secret";

/** The input data of a browser validation first (it is no correlation rule), then rule families in the order found, then the generic candidates. */
export function groupProposals(proposals: CorrelationProposal[]): ProposalGroup[] {
  const groups: ProposalGroup[] = [];
  for (const proposal of proposals) {
    const title = proposal.generic ? "Generic candidates" : proposal.input ? "Input data" : proposal.group;
    let group = groups.find((g) => g.title === title);
    if (!group) groups.push((group = { title, generic: proposal.generic, items: [] }));
    group.items.push(proposal);
  }
  const rank = (g: ProposalGroup) => (g.items.some((p) => p.input) ? -1 : Number(g.generic));
  return groups.sort((a, b) => rank(a) - rank(b));
}

/** Every proposal of a group switched on or off at once; a secret stays on. */
export function setGroup(chosen: Record<string, boolean>, group: ProposalGroup, on: boolean): Record<string, boolean> {
  return { ...chosen, ...Object.fromEntries(group.items.map((p) => [p.id, alwaysApplied(p) || on])) };
}

/** Whether all, none or some of a group's proposals are on. */
export function groupState(chosen: Record<string, boolean>, group: ProposalGroup): "all" | "none" | "some" {
  const on = group.items.filter((p) => alwaysApplied(p) || (chosen[p.id] ?? p.enabled)).length;
  return on === group.items.length ? "all" : on === 0 ? "none" : "some";
}

/** What the importer applies: the proposals' defaults, with every one switched by hand named by id. A secret is never named: it is always applied. */
export function correlationChoice(proposals: CorrelationProposal[], chosen: Record<string, boolean>, ruleFiles: string[]): CorrelationChoice {
  const skip: string[] = [];
  const include: string[] = [];
  for (const proposal of proposals) {
    if (alwaysApplied(proposal)) continue;
    const on = chosen[proposal.id] ?? proposal.enabled;
    if (on && !proposal.enabled) include.push(proposal.id);
    if (!on && proposal.enabled) skip.push(proposal.id);
  }
  return { noRules: false, generic: false, skip, include, ruleFiles };
}
