// Walks sanitized dashboard fixtures in Chrome. It does not print the fixture
// token and it does not talk to production.

import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { startFixtureServer } from "./dashboard-fixture-server.mjs";
import { FIXTURE_TOKEN } from "./fixtures/dashboard/states.mjs";

const chromeBin = process.env.CHROME;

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
      "document.getElementById('app') ? document.getElementById('app').textContent.slice(0, 500) : ''",
    ).catch(() => "");
    throw new Error("timed out waiting for " + expression + " :: " + text);
  }
}

async function launchChrome() {
  const chromeDir = await mkdtemp(join(tmpdir(), "watchdog-fixture-"));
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
      "--no-first-run",
      "--disable-background-networking",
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
      /* Chrome is still starting. */
    }
    await delay(150);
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
  await page.send("Emulation.setDeviceMetricsOverride", {
    width: 1440,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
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

async function refresh(page, fixture, name, fail) {
  fixture.setFixture(name, fail || "");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(350);
}

async function go(page, hash) {
  await page.eval(`document.querySelector('nav a[href="#${hash}"]').click()`);
  await page.wait(`location.hash.indexOf("${hash}") !== -1`);
  await delay(120);
}

async function text(page) {
  return page.eval("document.getElementById('app').textContent");
}

async function assertUptimeFits(page) {
  const result = await page.eval(`(() => {
    const cells = [...document.querySelectorAll("td.uptime")];
    return cells.every((cell) => {
      const box = cell.getBoundingClientRect();
      const bars = cell.querySelector(".bars");
      if (!bars) return true;
      const graphic = bars.getBoundingClientRect();
      const marks = [...bars.querySelectorAll(".bar")];
      const visible = marks.filter((mark) => mark.getBoundingClientRect().width >= 0.4);
      return (
        marks.length === 90 &&
        visible.length === 90 &&
        graphic.right <= box.right + 1 &&
        graphic.left >= box.left - 1 &&
        graphic.width <= box.width + 1
      );
    });
  })()`);
  if (!result) throw new Error("uptime graphic leaves its cell or is missing days");
}

let launched = null;
let fixture = null;
try {
  if (!chromeBin) throw new Error("CHROME is required");
  fixture = await startFixtureServer({ fixture: "healthy" });
  launched = await launchChrome();
  const page = await openPage(launched.browser, fixture.url + "/dashboard");
  await signIn(page);

  let body = await text(page);
  if (!body.includes("Infrastructure is current")) {
    throw new Error("healthy overview did not report current infrastructure");
  }
  await go(page, "incidents");
  body = await text(page);
  if (!body.includes("Incident timeline") || !body.includes("Recent incidents")) {
    throw new Error("healthy incidents hid the timeline or recorded history");
  }

  await refresh(page, fixture, "critical");
  await go(page, "overview");
  body = await text(page);
  if (!body.includes("1 monitor is down") || !body.includes("Needs attention")) {
    throw new Error("critical overview hid the down monitor or incident");
  }
  const attention = await page.eval(`(() => {
    const rows = [...document.querySelectorAll(".attention-row")].map((node) => node.textContent);
    return rows[0] || "";
  })()`);
  if (!attention.includes("Critical")) {
    throw new Error("critical incident was not first in the attention queue: " + attention);
  }

  await go(page, "monitors");
  await assertUptimeFits(page);
  body = await text(page);
  if (!body.includes("Availability") || !body.includes("Security")) {
    throw new Error("monitors table did not separate availability and security");
  }

  await refresh(page, fixture, "coverage-gap");
  await go(page, "security");
  body = await text(page);
  if (!body.includes("Healthy") || !body.includes("Unavailable") || !body.includes("Down")) {
    throw new Error("security page conflated availability and coverage");
  }
  if (
    body.includes("unavailable — service is up") ||
    body.includes("unavailable - service is up")
  ) {
    throw new Error("security page still uses the ambiguous unavailable/up label");
  }

  await refresh(page, fixture, "partial-history");
  await go(page, "monitors");
  body = await text(page);
  if (!body.includes("12/90 days") || !body.includes("partial")) {
    throw new Error("partial history was not labeled");
  }
  if (!body.includes("12d")) {
    throw new Error("partial window percentages were not marked as recorded days");
  }
  await assertUptimeFits(page);

  await refresh(page, fixture, "missing-history");
  await go(page, "monitors");
  body = await text(page);
  if (!body.includes("no history") && !body.includes("No daily history")) {
    throw new Error("missing history was presented as uptime");
  }
  if (body.includes("0d recorded")) {
    throw new Error("missing history was labeled as recorded days");
  }

  await refresh(page, fixture, "notifications");
  await go(page, "notifications");
  body = await text(page);
  if (!body.includes("Accepted by relay") || body.includes("relay_accepted")) {
    throw new Error("notification outcomes still use raw relay_accepted as the primary label");
  }
  if (!body.includes("Relay acceptance is not phone delivery")) {
    throw new Error("notifications page claimed more than relay acceptance");
  }
  if (!body.includes("Details") || body.includes("OutcomeEvidence")) {
    throw new Error("notification rows did not separate outcome from evidence details");
  }
  const badge = await page.eval(
    `document.querySelector('nav a[href="#notifications"] .nav-badge') ? document.querySelector('nav a[href="#notifications"] .nav-badge').textContent : ""`,
  );
  if (badge !== "12") {
    throw new Error(
      "notification badge used a capped list instead of the reported total: " + badge,
    );
  }

  await refresh(page, fixture, "many-findings");
  await go(page, "overview");
  body = await text(page);
  if (!body.includes("23") || !body.includes("Coverage")) {
    throw new Error("coverage-gap totals were limited by a presentation cap");
  }

  await refresh(page, fixture, "stale");
  await go(page, "overview");
  body = await text(page);
  if (body.includes("Infrastructure is current")) {
    throw new Error("stale scheduler evidence still produced an all-clear");
  }

  await refresh(page, fixture, "healthy");
  await go(page, "overview");
  await page.wait(`document.querySelector(".banner.ok") !== null`);
  await refresh(page, fixture, "healthy", "/v1/monitors");
  body = await text(page);
  if (body.includes("Infrastructure is current, monitoring is fresh")) {
    throw new Error("a failed refresh after success still showed a current all-clear");
  }
  if (!body.includes("stale") && !body.includes("unavailable") && !body.includes("could not")) {
    throw new Error("failed refresh did not mark evidence as stale or unavailable");
  }
  if (!body.includes("Checks stale") || body.includes("running monitors current")) {
    throw new Error("failed refresh left checks or infrastructure as a current all-clear");
  }
  if (body.includes("Vendor advisory feeds are complete")) {
    throw new Error("failed refresh left security coverage as a current all-clear");
  }

  await refresh(page, fixture, "recovered-open");
  await go(page, "incidents");
  body = await text(page);
  if (!body.includes("The incident stays open until it is closed")) {
    throw new Error("recovered monitor with an open incident was not explained");
  }

  for (const width of [390, 768, 1024, 1280, 1440, 1920]) {
    await page.send("Emulation.setDeviceMetricsOverride", {
      width,
      height: width < 800 ? 844 : 900,
      deviceScaleFactor: 1,
      mobile: width < 700,
    });
    await go(page, "monitors");
    const fits = await page.eval(
      `document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1`,
    );
    if (!fits) throw new Error("page overflows at " + width);
    if (width >= 768) {
      await assertUptimeFits(page);
      const ninety = await page.eval(
        `[...document.querySelectorAll("th")].some((node) => node.textContent === "90 days")`,
      );
      if (!ninety) throw new Error("90-day availability was hidden at " + width);
      const clipped = await page.eval(`(() => {
        const cells = [...document.querySelectorAll("td.num.right")];
        return cells.some((cell) => cell.scrollWidth > cell.clientWidth + 1);
      })()`);
      if (clipped) throw new Error("availability percentages are clipped at " + width);
    }
  }

  process.stdout.write("dashboard-fixture-browser-ok\n");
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
