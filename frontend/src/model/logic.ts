/* The few pure helpers every page shares. The operator console adds its
   presentation model to these in model.ts. Nothing here touches the page,
   so it runs under Node in the tests. */

export const MINUTE = 60000;
export const HOUR = 3600000;
export const DAY = 86400000;

export function duration(ms: number | null | undefined): string {
  if (typeof ms !== "number") return "\u2014";
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return seconds + " s";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return minutes + " min";
  const hours = Math.floor(minutes / 60);
  const spareMinutes = minutes % 60;
  if (hours < 48) return spareMinutes ? hours + " h " + spareMinutes + " min" : hours + " h";
  const days = Math.floor(hours / 24);
  const spareHours = hours % 24;
  return spareHours ? days + " d " + spareHours + " h" : days + " d";
}

export function ago(at: number | null | undefined, now: number): string {
  if (typeof at !== "number") return "never";
  const age = now - at;
  return age < 5000 ? "just now" : duration(age) + " ago";
}

export function countPhrase(count: number, one: string, many: string): string {
  return count + " " + (count === 1 ? one : many);
}

export type UptimeCoverage = {
  window: number;
  recorded: number;
  missing: number;
  failed: number;
  partial: boolean;
};

export function uptimeCoverage(days: unknown): UptimeCoverage {
  const list = Array.isArray(days) ? days : [];
  const recorded = list.filter((ratio) => typeof ratio === "number").length;
  const failed = list.filter((ratio) => typeof ratio === "number" && ratio < 1).length;
  return {
    window: list.length,
    recorded: recorded,
    missing: list.length - recorded,
    failed: failed,
    partial: list.length > 0 && recorded < list.length,
  };
}
