import { expect } from "@playwright/test";

export const FIXTURE_TOKEN = "dashboard-fixture-operator-token";
export const THEMES = ["light", "dark"];

export async function setFixture(request, fixture, options = {}) {
  const response = await request.post("/__playwright/fixture", {
    data: { fixture, ...options },
  });
  expect(response.ok(), "the fixture server accepted " + fixture).toBeTruthy();
}

export async function fixtureState(request) {
  const response = await request.get("/__playwright/fixture");
  expect(response.ok()).toBeTruthy();
  return response.json();
}

export async function preparePage(page, { theme = "light", signedIn = false } = {}) {
  await page.addInitScript(
    ({ nextTheme, token, signed }) => {
      localStorage.setItem("watchdog.theme", nextTheme);
      if (signed) sessionStorage.setItem("watchdog.token", token);
      else sessionStorage.removeItem("watchdog.token");
    },
    { nextTheme: theme, token: FIXTURE_TOKEN, signed: signedIn },
  );
}

export async function openConsole(page, hash = "overview") {
  await page.goto("/dashboard#" + hash);
  /* A second visit to the same hash would otherwise keep the previous fixture. */
  await page.reload();
  await expect(page.locator(".shell, .signin, [data-key='refresh']").first()).toBeVisible();
}

export async function signIn(page, token = FIXTURE_TOKEN) {
  await page.goto("/dashboard");
  await expect(page.getByRole("heading", { name: "Operator console" })).toBeVisible();
  await page.getByLabel("Operator token or read token").fill(token);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator(".shell")).toBeVisible();
}

export async function openSigned(
  page,
  request,
  { fixture = "healthy", theme = "light", hash = "overview", options = {} } = {},
) {
  await setFixture(request, fixture, options);
  await preparePage(page, { theme, signedIn: true });
  await openConsole(page, hash);
  await expect(page.locator(".shell")).toBeVisible();
}

export async function disableMotion(page) {
  /* Inline style tags violate the production CSP. Reduced motion is the
     policy-safe way to stop transitions before an accessibility scan. */
  await page.emulateMedia({ reducedMotion: "reduce" });
}

export function watchCsp(page) {
  const violations = [];
  page.on("console", (message) => {
    const text = message.text();
    if (/content security policy|refused to/i.test(text)) violations.push(text);
  });
  page.on("pageerror", (error) => {
    violations.push(String(error));
  });
  return violations;
}
