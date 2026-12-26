export type Credentials = { profile: string; region: string };

export type SecurityGroup = { id: string; name: string; problem: string | null };
export type GroupList = { scope: string; groups: SecurityGroup[] };

export const profileKey = "bt-aws-profile";

// The same profile name may resolve to a different account after an SSO change.
export function groupKey(connection: Pick<Credentials, "profile">, scope: string) {
  // Preserve the key used by existing local profile selections.
  return "bt-aws-group:" + JSON.stringify(["profile", connection.profile, scope]);
}

export function restoreGroup(groups: SecurityGroup[], saved: string) {
  return groups.some(group => group.id === saved && !group.problem) ? saved : "";
}
