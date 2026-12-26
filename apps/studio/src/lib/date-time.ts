import { SvelteMap } from "svelte/reactivity";

/**
 * How Studio writes dates and times: the date's order, a 24 or 12 hour clock and the time zone.
 * Each follows the system until it is chosen in the settings. The settings are a reactive map,
 * so whatever shows a time (charts, tables, lists) is written again when one changes.
 */
export type DateTimeSettings = { date: string; time: string; zone: string };
type Key = keyof DateTimeSettings;

export const SYSTEM = "system";
export const dateFormats = [
  { value: SYSTEM, label: "System" },
  { value: "yyyy-MM-dd", label: "2026-12-31" },
  { value: "dd-MM-yyyy", label: "31-12-2026" },
  { value: "dd/MM/yyyy", label: "31/12/2026" },
  { value: "dd.MM.yyyy", label: "31.12.2026" },
  { value: "MM/dd/yyyy", label: "12/31/2026" },
];
export const timeFormats = [
  { value: SYSTEM, label: "System" },
  { value: "24", label: "24-hour (13:45:30)" },
  { value: "12", label: "12-hour (1:45:30 PM)" },
];

const storage = { date: "bt-date-format", time: "bt-time-format", zone: "bt-time-zone" } as const;
const keys = Object.keys(storage) as Key[];

function validZone(zone: string): boolean {
  try { new Intl.DateTimeFormat(undefined, { timeZone: zone }); return true; } catch { return false; }
}
/** A stored value Studio still knows, else the system's. */
function known(key: Key, value: string | null | undefined): string {
  if (!value || value === SYSTEM) return SYSTEM;
  const valid = key === "zone" ? validZone(value) : (key === "date" ? dateFormats : timeFormats).some(f => f.value === value);
  return valid ? value : SYSTEM;
}

const store = typeof localStorage === "undefined" ? null : localStorage;
const chosen = new SvelteMap<Key, string>(keys.map(key => [key, known(key, store?.getItem(storage[key]))]));

export const dateTimeSettings = (): DateTimeSettings =>
  ({ date: chosen.get("date")!, time: chosen.get("time")!, zone: chosen.get("zone")! });

export function setDateTimeSettings(next: DateTimeSettings) {
  for (const key of keys) {
    const value = known(key, next[key]);
    store?.setItem(storage[key], value);
    chosen.set(key, value);
  }
}
// The detached windows (validation, chat) follow a change made in the main one.
if (typeof window !== "undefined") window.addEventListener("storage", event => {
  const key = keys.find(key => storage[key] === event.key);
  if (key) chosen.set(key, known(key, event.newValue));
});

export const systemZone = () => new Intl.DateTimeFormat().resolvedOptions().timeZone;
export function timeZones() {
  const names = new Set(["UTC", ...Intl.supportedValuesOf("timeZone")]);
  return [{ value: SYSTEM, label: `System (${systemZone()})` }, ...[...names].map(value => ({ value, label: value.replaceAll("_", " ") }))];
}

// Charts write their labels every frame, so formatters are kept.
const formatters = new Map<string, Intl.DateTimeFormat>();
function formatter(settings: DateTimeSettings, options: Intl.DateTimeFormatOptions) {
  const { time, zone } = settings;
  const key = JSON.stringify([time, zone, options]);
  let format = formatters.get(key);
  if (!format) {
    format = new Intl.DateTimeFormat(undefined, {
      ...options,
      ...(options.hour && time !== SYSTEM ? { hourCycle: time === "24" ? "h23" : "h12" } : {}),
      ...(zone === SYSTEM ? {} : { timeZone: zone }),
    });
    formatters.set(key, format);
  }
  return format;
}

const clock = { hour: "2-digit", minute: "2-digit", second: "2-digit" } as const;
const day = { year: "numeric", month: "2-digit", day: "2-digit" } as const;

/** The time of day, with `precise` to the millisecond. */
export function formatTime(ms: number, precise = false, settings = dateTimeSettings()): string {
  if (!Number.isFinite(ms)) return "—";
  return formatter(settings, precise ? { ...clock, fractionalSecondDigits: 3 } : clock).format(ms);
}

export function formatDate(ms: number, settings = dateTimeSettings()): string {
  if (!Number.isFinite(ms)) return "—";
  const format = formatter(settings, day);
  if (settings.date === SYSTEM) return format.format(ms);
  // Digits of the Gregorian calendar whatever the locale, as the chosen order shows them.
  const { year, month, date } = civil(ms, settings);
  const two = (n: number) => String(n).padStart(2, "0");
  return settings.date.replace("yyyy", String(year).padStart(4, "0")).replace("MM", two(month)).replace("dd", two(date));
}

export function formatDateTime(ms: number, options: { precise?: boolean; zone?: boolean } = {}, settings = dateTimeSettings()): string {
  if (!Number.isFinite(ms)) return "—";
  const text = `${formatDate(ms, settings)}${settings.date === SYSTEM ? "," : ""} ${formatTime(ms, options.precise, settings)}`;
  return options.zone ? `${text} ${zoneName(ms, settings)}` : text;
}

function zoneName(ms: number, settings: DateTimeSettings) {
  return formatter(settings, { timeZoneName: "short" }).formatToParts(ms).find(part => part.type === "timeZoneName")?.value ?? "";
}

const civilFormats = new Map<string, Intl.DateTimeFormat>();
/** The calendar date and time of `ms` in the chosen zone, as numbers. */
function civil(ms: number, { zone }: DateTimeSettings) {
  let format = civilFormats.get(zone);
  if (!format) {
    format = new Intl.DateTimeFormat("en-US", {
      calendar: "gregory", numberingSystem: "latn", hourCycle: "h23", ...clock,
      year: "numeric", month: "numeric", day: "numeric",
      ...(zone === SYSTEM ? {} : { timeZone: zone }),
    });
    civilFormats.set(zone, format);
  }
  const parts = Object.fromEntries(format.formatToParts(ms).map(part => [part.type, Number(part.value)]));
  return { year: parts.year, month: parts.month, date: parts.day, hour: parts.hour, minute: parts.minute, second: parts.second };
}

/** Seconds the chosen zone is ahead of UTC at `ms`. */
export function zoneOffset(ms: number, settings = dateTimeSettings()): number {
  if (!Number.isFinite(ms)) return 0;
  const { year, month, date, hour, minute, second } = civil(ms, settings);
  return Date.UTC(year, month - 1, date, hour, minute, second) / 1000 - Math.floor(ms / 1000);
}

/** What an exported HTML report needs to write its times as Studio does; null while all follow the system. */
export function reportClock(startsMs: number[], settings = dateTimeSettings()) {
  if (keys.every(key => settings[key] === SYSTEM)) return null;
  return {
    offsets: startsMs.map(ms => zoneOffset(ms, settings)),
    date: settings.date === SYSTEM ? null : settings.date,
    hour12: settings.time === "12",
  };
}
