// Walks the operator dashboard in Chrome against a server the caller already
// started. Hash navigation and section panels are exercised. This script does
// not print the operator token and it does not start a server.

import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const base = process.env.BASE_URL;
const token = process.env.OPERATOR_TOKEN;
const chromeBin = process.env.CHROME;

let chrome = null;
let chromeDir = "";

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
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.text || "page error");
    }
    return result.result ? result.result.value : undefined;
  }

  async text() {
    return this.eval(
      "document.getElementById('app') ? document.getElementById('app').textContent : ''",
    );
  }

  async wait(expression, timeout = 20000) {
    const deadline = Date.now() + timeout;
    while (Date.now() < deadline) {
      try {
        if (await this.eval("Boolean(" + expression + ")")) return;
      } catch {
        /* The page is still loading. */
      }
      await delay(150);
    }
    throw new Error("timed out waiting for " + expression + "\n" + (await this.text()));
  }
}

async function launchChrome() {
  chromeDir = await mkdtemp(join(tmpdir(), "watchdog-dashboard-"));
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
  chrome = spawn(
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
  const browser = new Browser(socket);
  return {
    async open(path) {
      const created = await browser.send("Target.createTarget", { url: "about:blank" });
      const attached = await browser.send("Target.attachToTarget", {
        targetId: created.targetId,
        flatten: true,
      });
      const page = new Page(browser, attached.sessionId);
      await page.send("Page.enable");
      await page.send("Runtime.enable");
      await page.send("Page.navigate", { url: base + path });
      await page.wait(
        `document.getElementById("app") && document.getElementById("app").childElementCount > 0`,
      );
      return page;
    },
  };
}

async function signIn(page) {
  await page.wait(`document.querySelector('input[name="token"]')`);
  const ok = await page.eval(
    `(() => {
      const input = document.querySelector('input[name="token"]');
      const button = document.querySelector('form button[type="submit"]');
      if (!input || !button) return false;
      input.value = ${JSON.stringify(token)};
      input.dispatchEvent(new Event("input", { bubbles: true }));
      button.click();
      return true;
    })()`,
  );
  if (!ok) throw new Error("could not sign in\n" + (await page.text()));
  await page.wait(`document.querySelector(".shell") !== null`, 30000);
  await page.wait(
    `(() => {
      const headings = [...document.querySelectorAll("h2")].map((node) => node.textContent);
      return headings.includes("Posture") || headings.includes("Estate") || headings.includes("Overview");
    })()`,
    30000,
  );
  await page.wait(`document.querySelector(".banner") !== null`);
  const branded = await page.eval(
    `Boolean(document.querySelector('img[src="/assets/v1/compact-dark.svg"], img[src="/assets/v1/lockup-dark.svg"], img[src="/assets/v1/compact-light.svg"]'))`,
  );
  if (!branded) throw new Error("canonical Watchdog logo was not rendered");
  await page.wait(`document.fonts.check("14px Geist")`, 10000);
}

async function runDashboard(page) {
  await page.wait(`document.querySelector('nav[aria-label="Sections"] a[href="#monitors"]')`);
  await page.eval(`document.querySelector('nav a[href="#monitors"]').click()`);
  await page.wait(`location.hash === "#monitors"`);
  await page.wait(
    `(() => {
      const headings = [...document.querySelectorAll("h2")].map((node) => node.textContent);
      return headings.includes("Monitors");
    })()`,
  );

  await page.eval(`document.querySelector('nav a[href="#security"]').click()`);
  await page.wait(`location.hash === "#security"`);
  await page.wait(
    `(() => {
      const headings = [...document.querySelectorAll("h2")].map((node) => node.textContent);
      return headings.includes("Vendor security");
    })()`,
  );

  await page.eval(`location.hash = "monitors/sfs-web"`);
  await page.wait(`location.hash === "#monitors/sfs-web"`);
  await page.wait(
    `document.querySelector('[data-key="toggle:sfs-web"][aria-expanded="true"]') !== null`,
    15000,
  );
  const filtered = await page.eval(
    `(() => {
      const input = document.querySelector('input[type="search"]');
      if (!input) return false;
      input.focus();
      input.value = "sfs-web";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      return input.value === "sfs-web";
    })()`,
  );
  if (!filtered) throw new Error("monitor search input was not found\n" + (await page.text()));

  await page.eval(`document.querySelector('nav a[href="#incidents"]').click()`);
  await page.wait(`location.hash === "#incidents"`);
  await page.wait(
    `(() => {
      const headings = [...document.querySelectorAll("h2")].map((node) => node.textContent);
      return (
        headings.some((text) => text.startsWith("Open incidents")) ||
        headings.some((text) => text === "Incident timeline")
      );
    })()`,
  );

  await page.eval(`document.querySelector('nav a[href="#overview"]').click()`);
  await page.wait(`location.hash === "#overview"`);

  await page.eval(`location.hash = "monitors"`);
  await page.wait(`location.hash === "#monitors"`);
  await page.eval(`(() => {
    const input = document.querySelector('input[type="search"]');
    input.focus();
    input.value = "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    for (const char of "sfs") {
      input.value += char;
      input.setSelectionRange(input.value.length, input.value.length);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
  })()`);
  await page.wait(`document.querySelector('input[type="search"]').value === "sfs"`);

  const csp = await page.eval(`Array.isArray(document.watchdogCsp)`);
  if (!csp) throw new Error("dashboard CSP diagnostics were not installed");
  const recorded = await page.eval(`document.watchdogCsp.length`);
  if (recorded) throw new Error("dashboard recorded a CSP violation");

  for (const width of [360, 390, 768, 1024, 1280, 1440, 1920]) {
    await page.send("Emulation.setDeviceMetricsOverride", {
      width,
      height: 800,
      deviceScaleFactor: 1,
      mobile: width < 700,
    });
    const fits = await page.eval(
      `document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1`,
    );
    if (!fits) throw new Error("page overflows at " + width);
    const uptimeFits = await page.eval(`(() => {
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
    if (!uptimeFits) throw new Error("uptime graphic leaves its cell at " + width);
  }
  await page.send("Emulation.clearDeviceMetricsOverride");

  const started = await page.eval(`(async () => {
    const token = sessionStorage.getItem("watchdog.token");
    const response = await fetch("/v1/monitors/sfs-web/maintenance", {
      method: "POST",
      headers: {
        authorization: "Bearer " + token,
        "content-type": "application/json",
      },
      body: JSON.stringify({ minutes: 30 }),
    });
    return response.ok;
  })()`);
  if (!started) throw new Error("maintenance window was not started");
  await page.eval(`location.hash = "monitors/sfs-web"`);
  await page.wait(`document.querySelector('[data-key="toggle:sfs-web"]') !== null`);
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await page.wait(`document.querySelector('[data-key^="maintenance-end:"]') !== null`);
  await page.eval(`document.querySelector('[data-key^="maintenance-end:"]').click()`);
  await page.wait(
    `document.getElementById("confirm-dialog") && document.getElementById("confirm-dialog").open`,
  );
  await page.eval(`document.querySelector('[data-key="confirm-cancel"]').click()`);
  await page.wait(`document.querySelector('[data-key^="maintenance-end:"]') !== null`);

  await page.eval(`location.hash = "admin"`);
  await page.wait(`document.querySelector('[data-key="manage:roster"]') !== null`);
  await page.eval(`(() => {
    const box = document.querySelector('[data-key="manage:roster"]');
    box.focus();
    box.value = "npub1example";
    box.dispatchEvent(new Event("input", { bubbles: true }));
    document.querySelector('[data-key="refresh"]').click();
  })()`);
  await page.wait(`document.querySelector('[data-key="manage:roster"]').value === "npub1example"`);
}

try {
  if (!base || !token || !chromeBin) {
    throw new Error("BASE_URL, OPERATOR_TOKEN, and CHROME are required");
  }
  const launched = await launchChrome();
  const page = await launched.open("/dashboard");
  await signIn(page);
  await runDashboard(page);
  process.stdout.write("dashboard-browser-ok\n");
} catch (error) {
  const message = token ? String(error).split(token).join("[redacted]") : String(error);
  console.error(message);
  process.exitCode = 1;
} finally {
  if (chrome && chrome.exitCode === null) {
    const closed = new Promise((resolve) => chrome.once("close", resolve));
    try {
      chrome.kill("SIGKILL");
    } catch {
      /* Chrome has already exited. */
    }
    await Promise.race([closed, delay(2000)]);
  }
  if (chromeDir) {
    await rm(chromeDir, { recursive: true, force: true }).catch(async () => {
      await delay(300);
      await rm(chromeDir, { recursive: true, force: true }).catch(() => {});
    });
  }
}
