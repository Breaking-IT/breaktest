import { getDomain } from 'tldts';
export type HostGroup = {domain: string; hosts: [string, number][]; requests: number};
export function groupHosts(hosts: [string, number][]): HostGroup[] {
  const groups = new Map<string, HostGroup>();
  for (const [host, count] of hosts) {
    const domain = getDomain(host, {allowPrivateDomains: true}) ?? host;
    const group = groups.get(domain) ?? {domain, hosts: [], requests: 0};
    group.hosts.push([host, count]); group.requests += count; groups.set(domain, group);
  }
  return [...groups.values()].sort((a,b)=>a.domain.localeCompare(b.domain)).map(group=>({...group, hosts: group.hosts.sort(([a],[b])=>a.localeCompare(b))}));
}
export function groupSelection(group: HostGroup, selected: Record<string, boolean>) {
  const count = group.hosts.filter(([host])=>selected[host]).length;
  return {checked: count === group.hosts.length, indeterminate: count > 0 && count < group.hosts.length};
}
