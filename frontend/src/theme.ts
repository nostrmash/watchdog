export type ThemePreference = "light" | "dark" | "system";

const THEME_KEY = "watchdog.theme";

export function storedTheme(): ThemePreference {
  try {
    const value = localStorage.getItem(THEME_KEY);
    if (value === "light" || value === "dark") return value;
  } catch {
    /* private mode */
  }
  return "system";
}

export function applyTheme(preference: ThemePreference): void {
  document.documentElement.setAttribute("data-theme", preference);
  document.documentElement.style.colorScheme = preference === "system" ? "light dark" : preference;
  try {
    localStorage.setItem(THEME_KEY, preference);
  } catch {
    /* private mode */
  }
}

export function resolvedTheme(preference: ThemePreference): "light" | "dark" {
  if (preference === "light" || preference === "dark") return preference;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
