import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { measureContrast, resolveAxeContrast } from "./contrast.mjs";
import { THEMES, disableMotion, openSigned } from "./helpers.mjs";

const SECTIONS = [
  "overview",
  "monitors",
  "incidents",
  "security",
  "notifications",
  "system",
  "settings/services",
];

async function scan(page, where) {
  await disableMotion(page);
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .analyze();
  const serious = results.violations.filter(
    (violation) => violation.impact === "serious" || violation.impact === "critical",
  );
  expect(
    serious,
    [
      where,
      ...serious.map(
        (violation) =>
          violation.id +
          " (" +
          violation.impact +
          "): " +
          violation.nodes
            .slice(0, 3)
            .map((node) => node.target.join(" "))
            .join("; "),
      ),
    ].join("\n"),
  ).toEqual([]);

  const unresolved = await resolveAxeContrast(page, results.incomplete);
  expect(unresolved, where + " left unresolved contrast combinations").toEqual([]);

  const contrast = await measureContrast(page);
  expect(contrast.checked.text, where + " measured text contrast").toBeGreaterThan(8);
  expect(contrast.failures, where + " contrast failures").toEqual([]);
}

for (const theme of THEMES) {
  test(
    "accessibility and contrast across sections in the " + theme + " theme",
    async ({ page, request }) => {
      await openSigned(page, request, { fixture: "delivery-matrix", theme, hash: "overview" });
      for (const section of SECTIONS) {
        await page.goto("/dashboard#" + section);
        await expect(page.locator(".shell")).toBeVisible();
        await scan(page, theme + " " + section);
      }

      await page.goto("/dashboard#settings/services");
      await page.locator('[data-key="edit:sfs-web"]').click();
      await expect(page.locator('[data-key="monitor-form"]')).toBeVisible();
      await scan(page, theme + " monitor form");

      await page.goto("/dashboard#settings/services");
      await page.locator('[data-key="remove:sfs-web"]').click();
      await expect(page.locator("#confirm-dialog")).toBeVisible();
      await scan(page, theme + " confirm dialog");
    },
  );

  test(
    "keyboard navigation and reduced motion in the " + theme + " theme",
    async ({ page, request }) => {
      await page.emulateMedia({ reducedMotion: "reduce" });
      await openSigned(page, request, { theme, hash: "overview" });
      /* Playwright WebKit on macOS follows Safari: Tab skips links unless the
       OS keyboard-navigation setting is on. Linux CI WebKit tabs to links.
       Native Safari remains a separate qualification. */
      if (process.platform === "darwin" && test.info().project.name === "webkit") {
        await page.getByRole("link", { name: "Skip to content" }).focus();
      } else {
        await page.keyboard.press("Tab");
      }
      await expect(page.getByRole("link", { name: "Skip to content" })).toBeFocused();
      await page.keyboard.press("Enter");
      await expect(page.locator("#dashboard-main")).toBeVisible();

      const motion = await page.evaluate(() => {
        const sample = document.querySelector("button, a, .shell");
        const style = getComputedStyle(sample);
        return {
          animation: style.animationDuration,
          transition: style.transitionDuration,
          reduced: window.matchMedia("(prefers-reduced-motion: reduce)").matches,
        };
      });
      expect(motion.reduced).toBeTruthy();
    },
  );
}

test("form errors are announced", async ({ page, request }) => {
  await openSigned(page, request, { theme: "light", hash: "settings/services" });
  await page.locator('[data-key="edit:sfs-web"]').click();
  await expect(page.locator('[data-key="monitor-form"]')).toBeVisible();
  await page.locator('[data-key="manage:monitorName"]').fill("");
  await page.getByRole("button", { name: "Save monitor" }).click();
  await expect(page.locator("#manage-monitorName-error")).toBeVisible();
  await expect(page.locator('[data-key="manage:monitorName"]')).toHaveAttribute(
    "aria-invalid",
    "true",
  );
});

test("narrow mobile layout keeps names and contrast", async ({ page, request }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openSigned(page, request, { fixture: "attention-matrix", theme: "dark", hash: "monitors" });
  await expect(page.locator('[data-key="mobile-nav"]')).toBeVisible();
  await scan(page, "dark 390 monitors");
});

test("tablet layout keeps names and contrast", async ({ page, request }) => {
  await page.setViewportSize({ width: 768, height: 1024 });
  await openSigned(page, request, {
    fixture: "attention-matrix",
    theme: "light",
    hash: "overview",
  });
  await scan(page, "light 768 overview");
  await page.goto("/dashboard#security");
  await expect(page.locator("#section-heading")).toHaveText("Security");
  await scan(page, "light 768 security");
});
