// Drives the embedded dashboard in headless Chrome over the DevTools protocol.
// The fixture suite, the screenshot matrix, the accessibility scan and the
// performance measurements all use this one implementation. It never prints
// the fixture token and it does not talk to production.

import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { FIXTURE_TOKEN, NOW } from "../fixtures/dashboard/states.mjs";

export { delay };

/* Every required reference viewport. 1363 x 936 is the production review viewport. */
export const VIEWPORTS = [
  [1920, 1080],
  [1440, 900],
  [1363, 936],
  [1280, 800],
  [1024, 768],
  [768, 1024],
  [390, 844],
  [360, 800],
];

export const SECTIONS = [
  "overview",
  "monitors",
  "incidents",
  "security",
  "notifications",
  "system",
  "settings",
];

class Browser {
  constructor(socket) {
    this.socket = socket;
    this.next = 1;
    this.pending = new Map();
    this.listeners = new Map();
    socket.addEventListener("message", (event) => {
      const message = JSON.parse(event.data);
      if (message.id && this.pending.has(message.id)) {
        const { resolve, reject } = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.error) reject(new Error(message.error.message));
        else resolve(message.result || {});
        return;
      }
      if (message.method && message.sessionId) {
        const handlers = this.listeners.get(message.sessionId);
        if (handlers) for (const handler of handlers) handler(message.method, message.params || {});
      }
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

  on(sessionId, handler) {
    if (!this.listeners.has(sessionId)) this.listeners.set(sessionId, []);
    this.listeners.get(sessionId).push(handler);
  }
}

export class Page {
  constructor(browser, sessionId) {
    this.browser = browser;
    this.sessionId = sessionId;
  }

  send(method, params) {
    return this.browser.send(method, params || {}, this.sessionId);
  }

  on(handler) {
    this.browser.on(this.sessionId, handler);
  }

  async eval(expression) {
    const result = await this.send("Runtime.evaluate", {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      const detail = result.exceptionDetails;
      throw new Error(
        (detail.exception && detail.exception.description) || detail.text || "page error",
      );
    }
    return result.result ? result.result.value : undefined;
  }

  async wait(expression, timeout = 20000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      try {
        if (await this.eval("Boolean(" + expression + ")")) return;
      } catch {
        /* The page is still loading. */
      }
      await delay(60);
    }
    const text = await this.eval(
      "document.getElementById('app') ? document.getElementById('app').textContent.slice(0, 500) : ''",
    ).catch(() => "");
    throw new Error("timed out waiting for " + expression + " :: " + text);
  }

  text() {
    return this.eval("document.getElementById('app').textContent");
  }

  async setViewport(width, height) {
    await this.send("Emulation.setDeviceMetricsOverride", {
      width,
      height,
      deviceScaleFactor: 1,
      mobile: width < 700,
    });
    await settle(this);
  }

  async screenshot(file) {
    const image = await this.send("Page.captureScreenshot", { format: "png", fromSurface: true });
    const bytes = Buffer.from(image.data, "base64");
    if (file) await writeFile(file, bytes);
    return bytes;
  }
}

function freePort() {
  return new Promise((resolve, reject) => {
    const probe = createServer();
    probe.once("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
}

export async function launchChrome() {
  const chromeBin = process.env.CHROME;
  if (!chromeBin) throw new Error("CHROME is required");
  const chromeDir = await mkdtemp(join(tmpdir(), "watchdog-dashboard-"));
  const debug = await freePort();
  const chrome = spawn(
    chromeBin,
    [
      "--headless=new",
      "--disable-gpu",
      "--no-sandbox",
      "--disable-dev-shm-usage",
      "--no-first-run",
      "--disable-background-networking",
      "--hide-scrollbars",
      "--force-color-profile=srgb",
      "--font-render-hinting=none",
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
    await delay(120);
  }
  if (!version) throw new Error("Chrome did not open a debugging port");
  const socket = new globalThis.WebSocket(version.webSocketDebuggerUrl);
  await new Promise((resolve, reject) => {
    socket.addEventListener("open", resolve);
    socket.addEventListener("error", () => reject(new Error("Chrome debugging socket failed")));
  });
  const browser = new Browser(socket);
  return {
    browser,
    version: version.Browser || "",
    async close() {
      const closed = new Promise((resolve) => chrome.once("close", resolve));
      try {
        chrome.kill("SIGKILL");
      } catch {
        /* Chrome has already exited. */
      }
      await Promise.race([closed, delay(2000)]);
      await rm(chromeDir, { recursive: true, force: true }).catch(() => {});
    },
  };
}

/* The page reads the clock for every "ago". A fixed clock, UTC and one locale
   make a fixture render the same text on every machine. */
const FROZEN_CLOCK = `(() => {
  const fixed = ${NOW};
  const Real = Date;
  class Frozen extends Real {
    constructor(...args) {
      if (args.length === 0) super(fixed);
      else super(...args);
    }
    static now() {
      return fixed;
    }
  }
  globalThis.Date = Frozen;
})();`;

export async function openPage(launched, url, options = {}) {
  const { browser } = launched;
  const created = await browser.send("Target.createTarget", { url: "about:blank" });
  const attached = await browser.send("Target.attachToTarget", {
    targetId: created.targetId,
    flatten: true,
  });
  const page = new Page(browser, attached.sessionId);
  await page.send("Page.enable");
  await page.send("Runtime.enable");
  await page.send("Emulation.setTimezoneOverride", { timezoneId: "UTC" });
  await page.send("Emulation.setLocaleOverride", { locale: "en-US" }).catch(() => {});
  if (options.frozenClock !== false) {
    await page.send("Page.addScriptToEvaluateOnNewDocument", { source: FROZEN_CLOCK });
  }
  if (options.reducedMotion !== false) {
    await page.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-reduced-motion", value: "reduce" }],
    });
  }
  if (options.signedIn) {
    await page.send("Page.addScriptToEvaluateOnNewDocument", {
      source: `try { sessionStorage.setItem("watchdog.token", ${JSON.stringify(FIXTURE_TOKEN)}); } catch {}`,
    });
  }
  if (options.theme) {
    await page.send("Page.addScriptToEvaluateOnNewDocument", {
      source: `try { localStorage.setItem("watchdog.theme", ${JSON.stringify(options.theme)}); } catch {}`,
    });
  }
  const [width, height] = options.viewport || [1440, 900];
  await page.send("Emulation.setDeviceMetricsOverride", {
    width,
    height,
    deviceScaleFactor: 1,
    mobile: width < 700,
  });
  if (options.beforeNavigate) await options.beforeNavigate(page);
  await page.send("Page.navigate", { url });
  await page.wait(
    `document.getElementById("app") && document.getElementById("app").childElementCount > 0`,
  );
  return page;
}

/* Waits until no request is in flight and the webfonts have been applied. */
export async function settle(page, timeout = 15000) {
  await page.wait(
    `(() => {
      const busy = document.querySelector('[data-key="refresh"]');
      return document.fonts.status === "loaded" && (!busy || !busy.disabled);
    })()`,
    timeout,
  );
  await page.eval(
    "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))",
  );
}

export async function signIn(page) {
  await page.wait(`document.querySelector('input[name="token"]')`);
  await page.eval(`(() => {
    const input = document.querySelector('input[name="token"]');
    input.value = ${JSON.stringify(FIXTURE_TOKEN)};
    input.dispatchEvent(new Event("input", { bubbles: true }));
    document.querySelector('form button[type="submit"]').click();
  })()`);
  await page.wait(`document.querySelector(".shell") !== null`, 30000);
  await settle(page);
}

/* Serves another fixture, or fails some routes, and refreshes the page. */
export async function refresh(page, fixture, name, options) {
  fixture.setFixture(name, options);
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(30);
  await settle(page);
}

export async function go(page, hash) {
  await page.eval(`location.hash = ${JSON.stringify(hash)}`);
  await page.wait(`location.hash === ${JSON.stringify("#" + hash)}`);
  await settle(page);
}

export async function setTheme(page, theme) {
  await page.eval(`document.querySelector('[data-key="theme:${theme}"]').click()`);
  await page.wait(`document.documentElement.getAttribute("data-theme") === "${theme}"`);
  await settle(page);
}

export function redact(error) {
  return String((error && error.stack) || error)
    .split(FIXTURE_TOKEN)
    .join("[redacted]");
}

/* What the operator can read on the page, as data. A test compares this with
   what a scenario must show, so it judges the rendered interface and not the
   state behind it. */
const SNAPSHOT = `(() => {
  const words = (node) => (node ? node.textContent.replace(/\\s+/g, " ").trim() : "");
  const tone = (node) =>
    node ? ["ok", "warn", "bad", "plain", "unknown"].find((kind) => node.classList.contains(kind)) || "" : "";
  const all = (selector, root) => [...(root || document).querySelectorAll(selector)];
  const kpis = {};
  for (const node of all(".kpi")) {
    kpis[words(node.querySelector(".label"))] = {
      value: words(node.querySelector(".value")),
      note: words(node.querySelector(".note")),
      tone: tone(node),
      name: node.getAttribute("aria-label") || words(node),
    };
  }
  const posture = {};
  for (const node of all('[data-key^="posture:"]')) {
    posture[node.getAttribute("data-key").slice(8)] = {
      label: words(node.querySelector(".status")),
      tone: tone(node.querySelector(".status")),
      detail: words(node.querySelector(".evidence")),
    };
  }
  const nav = {};
  for (const link of all('nav[aria-label="Sections"] a')) {
    if (link.getBoundingClientRect().width === 0) continue;
    const badge = link.querySelector(".nav-badge");
    nav[link.getAttribute("href").slice(1)] = {
      badge: badge ? words(badge) : "",
      tone: tone(badge),
      name: link.getAttribute("aria-label") || words(link),
      current: link.getAttribute("aria-current") === "page",
    };
  }
  const cards = {};
  for (const card of all("section.card")) {
    const title = words(card.querySelector("h2"));
    cards[title] = {
      head: words(card.querySelector("header")),
      text: words(card),
      pills: all("header .pill", card).map((node) => ({ text: words(node), tone: tone(node) })),
    };
  }
  return {
    hash: location.hash,
    title: words(document.querySelector("h1")),
    context: words(document.querySelector(".topbar .context, .context")),
    banners: all(".banner").map((node) => ({ tone: tone(node), text: words(node) })),
    notices: all(".notice").map((node) => ({ tone: tone(node), text: words(node) })),
    kpis,
    posture,
    nav,
    attention: all('[data-key^="attention:"]').map((node) => ({
      key: node.getAttribute("data-key").slice(10),
      pill: words(node.querySelector(".pill")),
      tone: tone(node.querySelector(".pill")),
      title: words(node.querySelector(".title")),
      meta: words(node.querySelector(".meta")),
      age: words(node.querySelector(".age")),
    })),
    cards,
    text: words(document.getElementById("dashboard-main") || document.getElementById("app")),
  };
})()`;

export function snapshot(page) {
  return page.eval(SNAPSHOT);
}

/* Throws with what the page showed, so a failure names the rendered state. */
export function expect(condition, message, shown) {
  if (condition) return;
  const detail = shown === undefined ? "" : "\n      shown: " + JSON.stringify(shown);
  throw new Error(message + detail);
}

/* Runs named scenarios and reports each one. `ONLY=text` runs the scenarios
   whose id or title contains the text. */
export function createSuite(name) {
  const only = process.env.ONLY || "";
  const results = [];
  return {
    async scenario(id, title, run) {
      if (only && !(id + " " + title).includes(only)) return;
      const started = Date.now();
      try {
        await run();
        results.push({ id, title, ok: true });
        process.stdout.write(
          "ok   " + id + "  " + title + " (" + (Date.now() - started) + " ms)\n",
        );
      } catch (error) {
        results.push({ id, title, ok: false });
        process.stdout.write(
          "FAIL " + id + "  " + title + "\n      " + redact(error.message || error) + "\n",
        );
      }
    },
    finish() {
      const failed = results.filter((result) => !result.ok);
      process.stdout.write(
        name +
          ": " +
          (results.length - failed.length) +
          " of " +
          results.length +
          " scenarios passed\n",
      );
      if (failed.length > 0 || results.length === 0) process.exitCode = 1;
      return failed.length === 0;
    },
  };
}
