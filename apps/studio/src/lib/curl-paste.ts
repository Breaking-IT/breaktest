// Helpers for the curl paste box of the import wizard.

/** Whether the pasted text holds at least one curl command. */
export function looksLikeCurl(text: string): boolean {
  return /(^|[\s;&|])(\$\s*)?curl(\.exe)?\s/m.test(text + " ");
}

/** The number of curl commands in the pasted text, as the importer splits them. */
export function countCurl(text: string): number {
  const joined = text.replace(/\\\r?\n/g, " ").replace(/\^\r?\n/g, " ");
  return joined.split(/\r?\n|;|&&|\|\|/).filter((part) => /^\s*(\$\s*)?curl(\.exe)?(\s|$)/.test(part)).length;
}

/** A file name for the plan, from the host of the first URL in the command: `api.example.com.yaml`. */
export function curlPlanName(text: string): string {
  const url = text.match(/https?:\/\/([^\/\s'"?#:]+)/i);
  const host = url?.[1]?.replace(/[^A-Za-z0-9._-]/g, "") ?? "";
  return host ? host : "curl";
}
