import { invoke, isTauri } from "@tauri-apps/api/core";

type RecorderSettings = { caDir: string; caDays: number };
const folderKey = "bt-record-ca-folder";
export const DEFAULT_CA_DAYS = 365;
const daysKey = "bt-record-ca-days";

export async function loadRecorderSettings(): Promise<RecorderSettings> {
  const initial = { caDir: localStorage.getItem(folderKey) ?? "", caDays: Number(localStorage.getItem(daysKey) ?? DEFAULT_CA_DAYS) };
  if (!isTauri()) return initial;
  const settings = await invoke<RecorderSettings>("recorder_settings_load", { initial });
  localStorage.removeItem(folderKey);
  localStorage.removeItem(daysKey);
  return settings;
}

export async function saveRecorderSettings(settings: RecorderSettings) {
  if (isTauri()) {
    await invoke("recorder_settings_save", { settings });
  } else {
    localStorage.setItem(folderKey, settings.caDir);
    localStorage.setItem(daysKey, String(settings.caDays));
  }
}
