// The correlation step of the HAR import wizard: proposals grouped for review, and the
// choice sent back to the importer.
import type { CorrelationChoice, CorrelationProposal } from "./backend";

export type ProposalGroup = { title: string; generic: boolean; items: CorrelationProposal[] };

/** Rule families in the order found, then the generic candidates. */
export function groupProposals(proposals: CorrelationProposal[]): ProposalGroup[] {
  const groups: ProposalGroup[] = [];
  for (const proposal of proposals) {
    const title = proposal.generic ? "Generic candidates" : proposal.group;
    let group = groups.find((g) => g.title === title);
    if (!group) groups.push((group = { title, generic: proposal.generic, items: [] }));
    group.items.push(proposal);
  }
  return groups.sort((a, b) => Number(a.generic) - Number(b.generic));
}

/** Every proposal of a group switched on or off at once. */
export function setGroup(chosen: Record<string, boolean>, group: ProposalGroup, on: boolean): Record<string, boolean> {
  return { ...chosen, ...Object.fromEntries(group.items.map((p) => [p.id, on])) };
}

/** Whether all, none or some of a group's proposals are on. */
export function groupState(chosen: Record<string, boolean>, group: ProposalGroup): "all" | "none" | "some" {
  const on = group.items.filter((p) => chosen[p.id] ?? p.enabled).length;
  return on === group.items.length ? "all" : on === 0 ? "none" : "some";
}

/** What the importer applies: the proposals' defaults, with every one switched by hand named by id. */
export function correlationChoice(proposals: CorrelationProposal[], chosen: Record<string, boolean>, ruleFiles: string[]): CorrelationChoice {
  const skip: string[] = [];
  const include: string[] = [];
  for (const proposal of proposals) {
    const on = chosen[proposal.id] ?? proposal.enabled;
    if (on && !proposal.enabled) include.push(proposal.id);
    if (!on && proposal.enabled) skip.push(proposal.id);
  }
  return { noRules: false, generic: false, skip, include, ruleFiles };
}
