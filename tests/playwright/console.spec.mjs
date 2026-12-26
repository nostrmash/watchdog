import { expect, test } from "@playwright/test";
import {
  FIXTURE_TOKEN,
  THEMES,
  fixtureState,
  openSigned,
  preparePage,
  setFixture,
  signIn,
  watchCsp,
} from "./helpers.mjs";

const SECTIONS = [
  ["overview", "Overview"],
  ["monitors", "Monitors"],
  ["incidents", "Incidents"],
  ["security", "Security"],
  ["notifications", "Notifications"],
  ["system", "System"],
  ["settings/services", "Settings"],
];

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

  test(
    "every operator section is reachable in the " + theme + " theme",
    async ({ page, request }) => {
      await openSigned(page, request, { theme, hash: "overview" });
      for (const [hash, heading] of SECTIONS) {
        await page.goto("/dashboard#" + hash);
        await expect(page.locator("#section-heading")).toHaveText(heading);
        await expect(page.locator(".shell")).toBeVisible();
      }
      await page.goto("/dashboard#settings/installation");
      await expect(page.locator("#section-heading")).toHaveText("Settings");
      await expect(page.getByRole("link", { name: "Installation" })).toBeVisible();
    },
  );

  test("monitor and project navigation in the " + theme + " theme", async ({ page, request }) => {
    await openSigned(page, request, { theme, hash: "monitors" });
    await page.goto("/dashboard#monitors/sfs-web");
    await expect(page.locator('[data-key="row:sfs-web"]')).toBeVisible();
    await expect(page.locator('[data-key="row:sfs-web"] .monitor-name')).toBeVisible();
    await page.goto("/dashboard#security");
    await expect(page.locator("#section-heading")).toHaveText("Security");
    await expect(page.locator('[data-key="security:sfs-alby-hub"]')).toBeVisible();
    await expect(page.getByRole("columnheader", { name: "Coverage" })).toBeVisible();
  });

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

  test(
    "empty, coverage-gap and error evidence in the " + theme + " theme",
    async ({ page, request }) => {
      await openSigned(page, request, { fixture: "empty", theme, hash: "monitors" });
      await expect(page.getByText("No monitor is configured yet.")).toBeVisible();
      await expect(page.getByText(/all[- ]clear/i)).toHaveCount(0);

      await openSigned(page, request, { fixture: "coverage-gap", theme, hash: "security" });
      await expect(page.locator("#section-heading")).toHaveText("Security");
      await expect(page.getByText(/incomplete|unavailable|stale|partial/i).first()).toBeVisible();

      await setFixture(request, "healthy", { fail: ["/v1/monitors"] });
      await preparePage(page, { theme, signedIn: true });
      await page.goto("/dashboard#overview");
      await page.reload();
      await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
      await expect(page.getByText(/no data to show/i)).toBeVisible();
      await expect(page.locator(".shell")).toHaveCount(0);
      await expect(page.getByText(/all[- ]clear/i)).toHaveCount(0);
    },
  );
}

test("loading state is announced before evidence arrives", async ({ page, request }) => {
  await setFixture(request, "healthy", { delay: { "/v1/monitors": 1_500 } });
  await preparePage(page, { theme: "light", signedIn: true });
  const pending = page.goto("/dashboard#overview");
  await expect(page.getByText("Loading dashboard…")).toBeVisible();
  await pending;
  await expect(page.locator("#section-heading")).toHaveText("Overview");
});

test("service versions and updates are visible from Overview and Monitors", async ({
  page,
  request,
}) => {
  await openSigned(page, request, { fixture: "service-versions" });
  const update = page.locator('[data-key="attention:update:sfs-btcpay"]');
  await expect(update).toContainText("Update available");
  await expect(update).toContainText("Installed 2.4.2 · Latest stable v2.5.0");
  await expect(page.locator('[data-key="attention:update:sfs-alby-hub"]')).toHaveCount(0);
  await update.click();

  const btcpay = page.locator('[data-key="row:sfs-btcpay"]');
  await expect(btcpay).toContainText("Installed 2.4.2");
  await expect(btcpay).toContainText("Update available");
  const alby = page.locator('[data-key="row:sfs-alby-hub"]');
  await expect(alby).toContainText("Installed 1.2.0");
  await expect(alby).toContainText("Up to date");
  const release = page
    .locator('[data-key="detail:sfs-btcpay"]')
    .getByRole("link", { name: "v2.5.0" });
  await expect(release).toHaveAttribute(
    "href",
    "https://github.com/btcpayserver/btcpayserver/releases/tag/v2.5.0",
  );
});

test.describe("touch sign-in", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true });

  test("the token field is readable at the default mobile zoom", async ({ page, request }) => {
    await setFixture(request, "healthy");
    await preparePage(page, { theme: "dark", signedIn: false });
    await page.goto("/dashboard");

    const token = page.getByLabel("Operator token or read token");
    await expect(token).toHaveCSS("font-size", "16px");
    await token.tap();
    await expect(token).toBeFocused();
    await token.fill(FIXTURE_TOKEN);
    await page.getByRole("button", { name: "Sign in" }).tap();

    await expect(page.locator("#section-heading")).toHaveText("Overview");
    expect(await page.evaluate(() => window.visualViewport?.scale)).toBe(1);
  });
});

test("compact mobile navigation", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openSigned(page, request, { theme: "light", hash: "overview" });
  await expect(page.locator('[data-key="mobile-nav"]')).toBeVisible();
  await page.locator('[data-key="mobile-nav"]').click();
  await expect(page.locator("#mobile-nav-sheet")).toBeVisible();
  await page.locator("#mobile-nav-sheet").getByRole("link", { name: "Monitors" }).click();
  await expect(page.locator("#section-heading")).toHaveText("Monitors");
});

for (const theme of THEMES) {
  test(
    "tablet layout keeps section navigation in the " + theme + " theme",
    async ({ page, request }) => {
      await page.setViewportSize({ width: 768, height: 1024 });
      await openSigned(page, request, { theme, hash: "overview" });
      await expect(page.locator("#section-heading")).toHaveText("Overview");
      await page.goto("/dashboard#incidents");
      await expect(page.locator("#section-heading")).toHaveText("Incidents");
      await page.goto("/dashboard#system");
      await expect(page.locator("#section-heading")).toHaveText("System");
    },
  );

  test("mobile layout keeps names in the " + theme + " theme", async ({ page, request }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await openSigned(page, request, { theme, hash: "overview" });
    await expect(page.locator('[data-key="mobile-nav"]')).toBeVisible();
    await page.locator('[data-key="mobile-nav"]').click();
    await page.locator("#mobile-nav-sheet").getByRole("link", { name: "Security" }).click();
    await expect(page.locator("#section-heading")).toHaveText("Security");
  });
}

test("a large monitor inventory remains navigable", async ({ page, request }) => {
  test.skip(test.info().project.name !== "chromium", "inventory timing is measured in Chromium");
  const started = Date.now();
  await openSigned(page, request, { fixture: "large-inventory", theme: "light", hash: "monitors" });
  await expect(page.locator("#section-heading")).toHaveText("Monitors");
  await expect(page.locator("[data-key^='row:']").first()).toBeVisible();
  const elapsed = Date.now() - started;
  test.info().annotations.push({ type: "inventory-ms", description: String(elapsed) });
  expect(elapsed, "a large inventory still becomes usable").toBeLessThan(15_000);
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
