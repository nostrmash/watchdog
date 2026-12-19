// Captures dashboard fixture screenshots into artifacts/. It does not print
// the fixture token and it does not talk to production.

import { spawn } from "node:child_process";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { startFixtureServer } from "./dashboard-fixture-server.mjs";
import { FIXTURE_TOKEN } from "./fixtures/dashboard/states.mjs";

const chromeBin = process.env.CHROME;
const outDir = process.env.SCREENSHOT_DIR || "artifacts/dashboard-visual";

class Browser {
  constructor(socket) {
    this.socket = socket;
    this.next = 1;
    this.pending = new Map();
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (!message.id || !this.pending.has(message.id)) return;
      const { resolve, reject } = this.pending.get(message.id);
      this.pending.delete(message.id);
      if (message.error) reject(new Error(message.error.message));
      else resolve(message.result || {});
    });
  }

  send(method, params = {}, sessionId) {
    const id = this.next++;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    this.socket.send(JSON.stringify(payload));
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
    });
  }
}

class Page {
  constructor(browser, sessionId) {
    this.browser = browser;
    this.sessionId = sessionId;
  }

  send(method, params) {
    return this.browser.send(method, params || {}, this.sessionId);
  }

  async eval(expression) {
    const result = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.text || "page error");
    return result.result ? result.result.value : undefined;
  }

  async wait(expression, timeout = 20000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      try {
        if (await this.eval("Boolean(" + expression + ")")) return;
      } catch {
        /* still loading */
      }
      await delay(120);
    }
    const text = await this.eval(
      "document.getElementById('app') ? document.getElementById('app').textContent.slice(0, 400) : ''",
    ).catch(() => "");
    throw new Error("timed out waiting for " + expression + " :: " + text);
  }
}

async function launchChrome() {
  const chromeDir = await mkdtemp(join(tmpdir(), "watchdog-shots-"));
  const debug = await new Promise((resolve, reject) => {
    const probe = spawn("python3", [
      "-c",
      'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()',
    ]);
    let out = "";
    probe.stdout.on("data", (chunk) => {
      out += chunk.toString();
    });
    probe.on("close", (code) =>
      code === 0 ? resolve(out.trim()) : reject(new Error("no debug port")),
    );
  });
  const chrome = spawn(
    chromeBin,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-dev-shm-usage",
      "--hide-scrollbars",
      "--remote-debugging-port=" + debug,
      "--remote-allow-origins=*",
      "--user-data-dir=" + chromeDir,
      "about:blank",
    ],
    { stdio: "ignore" },
  );
  const deadline = Date.now() + 20000;
  let version;
  while (Date.now() < deadline) {
    try {
      const response = await globalThis.fetch("http://127.0.0.1:" + debug + "/json/version");
      if (response.ok) {
        version = await response.json();
        break;
      }
    } catch {
      /* starting */
    }
    await delay(120);
  }
  if (!version) throw new Error("Chrome did not open a debugging port");
  const socket = new globalThis.WebSocket(version.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve);
    socket.addEventListener("error", () => reject(new Error("Chrome debugging socket failed")));
  });
  return { chrome, chromeDir, browser: new Browser(socket) };
}

async function openPage(browser, url) {
  const created = await browser.send("Target.createTarget", { url: "about:blank" });
  const attached = await browser.send("Target.attachToTarget", {
    targetId: created.targetId,
    flatten: true,
  });
  const page = new Page(browser, attached.sessionId);
  await page.send("Page.enable");
  await page.send("Runtime.enable");
  await page.send("Page.navigate", { url });
  await page.wait(
    `document.getElementById("app") && document.getElementById("app").childElementCount > 0`,
  );
  return page;
}

async function signIn(page) {
  await page.wait(`document.querySelector('input[name="token"]')`);
  await page.eval(`(() => {
    const input = document.querySelector('input[name="token"]');
    const button = document.querySelector('form button[type="submit"]');
    input.value = ${JSON.stringify(FIXTURE_TOKEN)};
    input.dispatchEvent(new Event("input", { bubbles: true }));
    button.click();
  })()`);
  await page.wait(`document.querySelector(".shell") !== null`, 30000);
  await page.wait(`document.querySelector(".banner") !== null`, 30000);
}

async function shot(page, name) {
  const image = await page.send("Page.captureScreenshot", { format: "png", fromSurface: true });
  await writeFile(join(outDir, name + ".png"), Buffer.from(image.data, "base64"));
}

async function setViewport(page, width, height) {
  await page.send("Emulation.setDeviceMetricsOverride", {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: width < 700,
  });
}

async function setTheme(page, theme) {
  await page.eval(`document.querySelector('[data-key="theme:${theme}"]').click()`);
  await page.wait(`document.documentElement.getAttribute("data-theme") === "${theme}"`);
}

async function go(page, hash) {
  await page.eval(`document.querySelector('nav a[href="#${hash}"]').click()`);
  await page.wait(`location.hash.indexOf("${hash}") !== -1`);
  await delay(150);
}

async function collapseDetails(page) {
  await page.eval(`(() => {
    for (const open of document.querySelectorAll('[aria-expanded="true"]')) open.click();
  })()`);
  await delay(120);
}

const SECTIONS = [
  "overview",
  "monitors",
  "incidents",
  "security",
  "notifications",
  "system",
  "settings",
];

let launched = null;
let fixture = null;
try {
  if (!chromeBin) throw new Error("CHROME is required");
  await mkdir(outDir, { recursive: true });
  fixture = await startFixtureServer({ fixture: "healthy" });
  launched = await launchChrome();
  const page = await openPage(launched.browser, fixture.url + "/dashboard");
  await setViewport(page, 1440, 900);
  await shot(page, "signin-light-1440");
  await signIn(page);

  fixture.setFixture("healthy", "", 1500);
  await page.send("Page.reload");
  await page.wait(`document.body.textContent.indexOf("Loading dashboard") !== -1`);
  await shot(page, "loading-overview-light-1440");
  await page.wait(`document.querySelector(".banner") !== null`, 30000);
  fixture.setFixture("healthy");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);

  for (const theme of ["light", "dark"]) {
    await setTheme(page, theme);
    fixture.setFixture("healthy");
    await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
    await delay(300);
    await go(page, "overview");
    await page.wait(`document.querySelector(".banner") !== null`);
    for (const section of SECTIONS) {
      await go(page, section);
      await shot(page, "healthy-" + section + "-" + theme + "-1440");
    }
  }

  const states = [
    ["critical", "overview"],
    ["critical", "incidents"],
    ["coverage-gap", "security"],
    ["coverage-gap", "overview"],
    ["stale", "overview"],
    ["partial-history", "monitors"],
    ["notifications", "notifications"],
    ["recovered-open", "incidents"],
    ["paused", "monitors"],
    ["long-names", "monitors"],
    ["empty", "overview"],
  ];
  await setTheme(page, "dark");
  for (const [name, section] of states) {
    fixture.setFixture(name);
    await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
    await delay(400);
    await go(page, section);
    await shot(page, name + "-" + section + "-dark-1440");
  }

  fixture.setFixture("partial-history");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await go(page, "monitors");
  await page.eval(`document.querySelector('[data-key="toggle:sfs-web"]').click()`);
  await page.wait(`document.querySelector("tr.detail") !== null`);
  await shot(page, "partial-history-monitor-detail-dark-1440");

  fixture.setFixture("notifications");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await go(page, "notifications");
  await page.eval(`(() => {
    const button = [...document.querySelectorAll("button")].find((node) => node.textContent === "Details");
    if (button) button.click();
  })()`);
  await delay(150);
  await shot(page, "notifications-evidence-dark-1440");
  await collapseDetails(page);
  fixture.setFixture("missing-history");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);
  await go(page, "monitors");
  await collapseDetails(page);
  await shot(page, "missing-history-monitors-dark-1440");

  fixture.setFixture("many-findings");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);
  await go(page, "overview");
  await shot(page, "many-findings-overview-dark-1440");
  await go(page, "security");
  await shot(page, "many-findings-security-dark-1440");

  fixture.setFixture("healthy");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);
  fixture.setFixture("healthy", "/v1/monitors");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(400);
  await go(page, "overview");
  await shot(page, "failed-refresh-overview-dark-1440");
  fixture.setFixture("healthy");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);
  fixture.setFixture("healthy", "*");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(400);
  await go(page, "overview");
  await shot(page, "error-overview-dark-1440");
  fixture.setFixture("healthy");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);

  fixture.setFixture("many-monitors");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(400);
  await go(page, "monitors");
  await shot(page, "many-monitors-monitors-dark-1440");

  fixture.setFixture("healthy");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(300);
  await go(page, "settings");
  for (const section of ["alerts", "credentials", "installation", "history"]) {
    await page.eval(`location.hash = "settings/${section}"`);
    await delay(200);
    await shot(page, "healthy-settings-" + section + "-dark-1440");
  }
  await page.eval(`document.querySelector('[data-key="collapse"]').click()`);
  await delay(150);
  await go(page, "overview");
  await shot(page, "healthy-overview-collapsed-dark-1440");
  await page.eval(`document.querySelector('[data-key="collapse"]').click()`);

  await go(page, "monitors");
  await collapseDetails(page);
  await setTheme(page, "light");
  for (const [width, height, label] of [
    [1920, 1080, "1920"],
    [1280, 800, "1280"],
    [1024, 768, "1024"],
    [768, 1024, "768"],
    [390, 844, "390"],
  ]) {
    fixture.setFixture("critical");
    await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
    await collapseDetails(page);
    await setViewport(page, width, height);
    const sections = width <= 1024 ? SECTIONS : ["overview", "monitors", "notifications"];
    for (const section of sections) {
      await go(page, section);
      if (section === "monitors") await collapseDetails(page);
      await shot(page, "critical-" + section + "-light-" + label);
    }
    if (width === 390) {
      fixture.setFixture("notifications");
      await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
      await delay(300);
      await go(page, "notifications");
      await shot(page, "notifications-notifications-light-390");
    }
  }

  await setViewport(page, 1440, 900);
  await page.eval(
    `document.querySelector('button') && [...document.querySelectorAll("button")].find((node) => node.textContent === "Sign out").click()`,
  );
  await page.wait(`document.querySelector('input[name="token"]')`);
  await setTheme(page, "dark");
  await shot(page, "signin-dark-1440");

  process.stdout.write("dashboard-screenshots-ok " + outDir + "\n");
} catch (error) {
  console.error(String(error).split(FIXTURE_TOKEN).join("[redacted]"));
  process.exitCode = 1;
} finally {
  if (launched && launched.chrome) {
    try {
      launched.chrome.kill("SIGKILL");
    } catch {
      /* Chrome has already exited. */
    }
    await rm(launched.chromeDir, { recursive: true, force: true }).catch(() => {});
  }
  if (fixture && fixture.server) fixture.server.close();
}
