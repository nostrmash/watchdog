import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { defineConfig, devices } from "@playwright/test";

const port = Number(process.env.PLAYWRIGHT_PORT || 8792);
const baseURL = "http://127.0.0.1:" + port;
/* macOS 27 TCC-protects the shared Firefox app-data directory. Point the
   bundled browser at a writable test directory instead. */
const firefoxAppData = join(tmpdir(), "watchdog-playwright-firefox");
mkdirSync(firefoxAppData, { recursive: true });

export default defineConfig({
  testDir: "tests/playwright",
  fullyParallel: false,
  workers: 1,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["github"], ["html", { open: "never" }]] : "list",
  timeout: 45_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL,
    trace: "on-first-retry",
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"] } },
    {
      name: "firefox",
      use: {
        ...devices["Desktop Firefox"],
        launchOptions: {
          env: {
            ...process.env,
            MOZ_APP_DATA: firefoxAppData,
            MOZ_LOCAL_APP_DATA: firefoxAppData,
          },
        },
      },
    },
    { name: "webkit", use: { ...devices["Desktop Safari"] } },
  ],
  webServer: {
    command: "node tests/dashboard-fixture-server.mjs",
    url: baseURL + "/dashboard",
    reuseExistingServer: false,
    timeout: 30_000,
    env: {
      ...process.env,
      PORT: String(port),
      FIXTURE: "healthy",
      WATCHDOG_FIXTURE_CONTROL: "1",
    },
  },
});
