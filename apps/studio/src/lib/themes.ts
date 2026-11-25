export const themes = [
  {value:"system", label:"System"},
  {value:"light", label:"Light"},
  {value:"dark", label:"Dark"},
  {value:"evergreen", label:"Evergreen"},
  {value:"amethyst", label:"Amethyst"},
  {value:"parchment", label:"Parchment"},
  {value:"glacier", label:"Glacier"},
  {value:"blueprint", label:"Blueprint"},
  {value:"ember", label:"Ember"},
  {value:"sakura", label:"Sakura"},
  {value:"citron", label:"Citron"},
] as const;

export type Theme = typeof themes[number]["value"];

export function savedTheme(): Theme {
  const stored = localStorage.getItem("bt-theme");
  return themes.find(theme => theme.value === stored)?.value ?? "system";
}

export function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
}
