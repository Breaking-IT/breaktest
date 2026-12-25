import assert from "node:assert/strict";
import test from "node:test";
import { dateTimeSettings, formatDate, formatDateTime, formatTime, reportClock, setDateTimeSettings, zoneOffset } from "../src/lib/date-time.ts";
import { timeAxis, timeLabel } from "../src/lib/chart-time.ts";

const at = Date.UTC(2026, 11, 25, 12, 56, 43, 120);
const system = { date: "system", time: "system", zone: "system" };
test.afterEach(() => setDateTimeSettings(system));

test("everything follows the system until it is chosen", () => {
  assert.deepEqual(dateTimeSettings(), system);
  assert.equal(formatTime(at), new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit" }).format(at));
  assert.equal(reportClock([at]), null);
});

test("a chosen date, clock and time zone are used for dates, times and chart labels", () => {
  setDateTimeSettings({ date: "yyyy-MM-dd", time: "24", zone: "Asia/Tokyo" });
  assert.equal(formatDateTime(at), "2026-12-25 21:56:43");
  assert.equal(formatTime(at, true).replace(",", "."), "21:56:43.120");
  assert.equal(timeLabel(2, at, true), "21:56:45");
  setDateTimeSettings({ date: "dd/MM/yyyy", time: "12", zone: "America/New_York" });
  assert.match(formatDateTime(at), /^25\/12\/2026 0?7:56:43\sAM$/i);
  // The date is the zone's own.
  setDateTimeSettings({ date: "dd-MM-yyyy", time: "24", zone: "Pacific/Auckland" });
  assert.equal(formatDate(at), "26-12-2026");
});

test("clock ticks fall on round times of a zone half an hour off UTC", () => {
  setDateTimeSettings({ date: "system", time: "24", zone: "Asia/Kolkata" });
  assert.equal(zoneOffset(at), 19_800);
  assert.deepEqual(timeAxis([0, 7200], Date.UTC(2026, 11, 25, 12, 0), true).map(t => t.label).filter(l => !/:(00|30):00$/.test(l)), []);
});

test("unknown settings fall back to the system; a missing time is a dash", () => {
  setDateTimeSettings({ date: "nonsense", time: "25", zone: "Mars/Olympus" });
  assert.deepEqual(dateTimeSettings(), system);
  assert.equal(formatDateTime(NaN), "—");
});

test("a report gets each run's offset, so daylight saving between two runs is kept", () => {
  setDateTimeSettings({ date: "yyyy-MM-dd", time: "12", zone: "Europe/Amsterdam" });
  assert.deepEqual(reportClock([at, Date.UTC(2026, 6, 1)]), { offsets: [3600, 7200], date: "yyyy-MM-dd", hour12: true });
});
