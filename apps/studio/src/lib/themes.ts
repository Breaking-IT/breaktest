export const themes = [
  {value:"system", label:"System"},
  {value:"light", label:"Light"},
  {value:"dark", label:"Dark"},
  {value:"midnight", label:"Midnight"},
  {value:"graphite", label:"Graphite"},
  {value:"lichen", label:"Lichen"},
  {value:"parchment", label:"Parchment"},
  {value:"glacier", label:"Glacier"},
] as const;

export type Theme = typeof themes[number]["value"];

/** The chosen theme; Dark when none was chosen or the chosen one no longer exists. */
export function savedTheme(): Theme {
  const stored = localStorage.getItem("bt-theme");
  return themes.find(theme => theme.value === stored)?.value ?? "dark";
}

export function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
}
