import { expect, test } from "@playwright/test";
import {
  THEMES,
  fixtureState,
  openSigned,
  preparePage,
  setFixture,
  signIn,
  watchCsp,
} from "./helpers.mjs";

test("records the Playwright browser version", async ({ browser, browserName }) => {
  const version = browser.version();
  expect(version, browserName + " reports a version").toMatch(/\d/);
  test.info().annotations.push({ type: "browser", description: browserName + " " + version });
  console.log("qualified " + browserName + " " + version);
});

for (const theme of THEMES) {
  test("sign-in and session termination in the " + theme + " theme", async ({ page, request }) => {
    const violations = watchCsp(page);
    await setFixture(request, "healthy");
    await preparePage(page, { theme, signedIn: false });
    await signIn(page);
    await expect(page.locator("#section-heading")).toHaveText("Overview");
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.getByRole("button", { name: "Sign out" }).click();
    await expect(page.getByRole("heading", { name: "Operator console" })).toBeVisible();
    await expect(page.getByRole("button", { name: "Sign out" })).toHaveCount(0);
    expect(violations, "the session stayed inside the content security policy").toEqual([]);
  });

  test(
    "overview, monitors, notifications and settings in the " + theme + " theme",
    async ({ page, request }) => {
      await openSigned(page, request, { theme, hash: "overview" });
      await expect(page.locator("#section-heading")).toHaveText("Overview");
      await expect(page.getByText("SmartFlowSocial").first()).toBeVisible();

      await page.goto("/dashboard#monitors");
      await expect(page.locator("#section-heading")).toHaveText("Monitors");
      await expect(page.locator('[data-key="row:sfs-web"]')).toBeVisible();

      await page.goto("/dashboard#notifications");
      await expect(page.locator("#section-heading")).toHaveText("Notifications");

      await page.goto("/dashboard#settings/services");
      await expect(page.locator("#section-heading")).toHaveText("Settings");
      await expect(page.locator('[data-key="pause:sfs-web"]')).toBeVisible();
    },
  );

  test("configuration conflict handling in the " + theme + " theme", async ({ page, request }) => {
    await openSigned(page, request, { theme, hash: "settings/services" });
    await setFixture(request, "healthy", {
      refuse: { "/v1/operator/monitors/pause": [409, "catalog publish conflict"] },
    });
    await page.locator('[data-key="pause:sfs-web"]').click();
    await expect(page.getByText("Reload and discard local changes")).toBeVisible();
    await expect(page.getByText("Overwrite reviewed revision")).toBeVisible();
    await expect(page.getByRole("columnheader", { name: "Your draft" })).toBeVisible();
    await expect(page.getByRole("columnheader", { name: "Latest catalog" })).toBeVisible();
    const state = await fixtureState(request);
    const posts = state.requests.filter((line) =>
      line.startsWith("POST /v1/operator/monitors/pause"),
    );
    expect(posts.length, "the conflicting write is sent once").toBe(1);
  });

  test("Base UI confirmation dialog in the " + theme + " theme", async ({ page, request }) => {
    await openSigned(page, request, { theme, hash: "settings/services" });
    await page.locator('[data-key="remove:sfs-web"]').click();
    const dialog = page.locator("#confirm-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog).toHaveAttribute("role", "alertdialog");
    await expect(page.locator('[data-key="confirm-cancel"]')).toBeFocused({ timeout: 5_000 });
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(page.locator('[data-key="remove:sfs-web"]')).toBeFocused();
  });

  test(
    "stale and unavailable monitoring evidence in the " + theme + " theme",
    async ({ page, request }) => {
      await openSigned(page, request, { fixture: "stale", theme, hash: "overview" });
      await expect(page.getByText(/stale/i).first()).toBeVisible();

      await openSigned(page, request, {
        fixture: "healthy",
        theme,
        hash: "overview",
        options: { fail: ["/v1/incidents?status=open"] },
      });
      await expect(page.getByText("Incident evidence is unavailable")).toBeVisible();
      await expect(page.getByText(/all[- ]clear/i)).toHaveCount(0);
    },
  );
}

test("compact mobile navigation", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openSigned(page, request, { theme: "light", hash: "overview" });
  await expect(page.locator('[data-key="mobile-nav"]')).toBeVisible();
  await page.locator('[data-key="mobile-nav"]').click();
  await expect(page.locator("#mobile-nav-sheet")).toBeVisible();
  await page.locator("#mobile-nav-sheet").getByRole("link", { name: "Monitors" }).click();
  await expect(page.locator("#section-heading")).toHaveText("Monitors");
});

test("an invalid token stays on the sign-in form", async ({ page, request }) => {
  await setFixture(request, "healthy");
  await preparePage(page, { theme: "dark", signedIn: false });
  await page.goto("/dashboard");
  await page.getByLabel("Operator token or read token").fill("token with spaces");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("A token has no spaces and only ASCII characters.")).toBeVisible();
  await expect(page.locator(".shell")).toHaveCount(0);
});
