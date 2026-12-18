// Clicks through /setup on a server the caller already started.
// One test alert is sent after the authority says the recipient has joined.
// This script does not print the operator token and it does not start a server.

import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const base = process.env.BASE_URL;
const token = process.env.OPERATOR_TOKEN;
const recipient = (process.env.RECIPIENT || "").trim().toLowerCase();
const chromeBin = process.env.CHROME;
const activate =
  process.env.ACTIVATE_MONITORING !== "false" && process.env.ACTIVATE_MONITORING !== "0";

const project = {
  id: "positive-orders",
  name: "Positive orders",
  monitor: "positive-orders-web",
  monitorName: "Positive orders web",
  url: "https://1.1.1.1/health",
};

let chrome = null;
let chromeDir = "";

function redact(text) {
  return token ? String(text).split(token).join("[redacted]") : String(text);
}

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
        /* The page is still navigating. */
      }
      await delay(150);
    }
    throw new Error("timed out waiting for " + expression + "\n" + (await this.text()));
  }

  async fill(key, value) {
    const selector = `[data-key="${key}"]`;
    const ok = await this.eval(
      `(() => {
        const input = document.querySelector(${JSON.stringify(selector)});
        if (!input) return false;
        input.focus();
        input.value = ${JSON.stringify(value)};
        input.dispatchEvent(new Event("input", { bubbles: true }));
        return input.value === ${JSON.stringify(value)};
      })()`,
    );
    if (!ok) throw new Error("could not fill " + key + "\n" + (await this.text()));
  }

  async click(selector) {
    const ok = await this.eval(
      `(() => {
        const node = document.querySelector(${JSON.stringify(selector)});
        if (!node || node.disabled) return false;
        node.click();
        return true;
      })()`,
    );
    if (!ok) throw new Error("could not click " + selector + "\n" + (await this.text()));
  }

  async heading(name, timeout) {
    await this.wait(
      `document.getElementById("setup-heading") && document.getElementById("setup-heading").textContent === ${JSON.stringify(name)}`,
      timeout,
    );
  }
}

async function launchChrome() {
  chromeDir = await mkdtemp(join(tmpdir(), "watchdog-positive-"));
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
      await page.send("Network.enable");
      await page.send("Page.navigate", { url: base + path });
      await page.wait(
        `document.getElementById("app") && document.getElementById("app").childElementCount > 0`,
      );
      return page;
    },
  };
}

async function signIn(page) {
  await page.wait(`document.querySelector('[data-key="token"]')`);
  await page.fill("token", token);
  await page.click('[data-action="continue"]');
  await page.wait(`document.getElementById("setup-heading")`);
}

async function api(path) {
  const response = await globalThis.fetch(base + path, {
    headers: { authorization: "Bearer " + token },
  });
  const data = await response.json().catch(() => ({}));
  return { status: response.status, data };
}

async function reopen(page) {
  await page.eval("window.__watchdogSetup = 1");
  await page.send("Page.navigate", { url: base + "/setup?project=" + project.id });
  await page.wait(
    `window.__watchdogSetup !== 1 && (document.getElementById("setup-heading") || document.querySelector('[data-key="token"]'))`,
  );
  if (await page.eval(`Boolean(document.querySelector('[data-key="token"]'))`)) {
    await signIn(page);
  }
}

async function scenario(session) {
  const page = await session.open("/setup");
  await signIn(page);
  await page.heading("Service");
  await page.fill("project", project.id);
  await page.fill("name", project.name);
  await page.click('[data-action="save-project"]');
  await page.wait(`document.querySelector('[data-project="${project.id}"]')`);
  await page.heading("Service");
  await page.fill("monitor", project.monitor);
  await page.fill("monitorName", project.monitorName);
  await page.fill("url", project.url);
  await page.click('[data-action="save-target"]');
  await page.wait(`document.querySelector('[data-monitor="${project.monitor}"]')`);
  await page.heading("Service");
  await page.fill("interval", "60");
  await page.fill("failure", "3");
  await page.fill("recovery", "2");
  await page.click('[data-action="save-check"]');
  await page.heading("Where alerts go");
  const senderReady = await page.eval(
    `document.getElementById("app").textContent.includes("A dedicated sender is ready. Its private key stays on this server.") || document.getElementById("app").textContent.includes("The existing sender was kept.")`,
  );
  await page.click('[data-action="generate-sender"]');
  await page.wait(
    senderReady
      ? `document.getElementById("app").textContent.includes("The existing sender was kept.")`
      : `document.getElementById("app").textContent.includes("A dedicated sender is ready. Its private key stays on this server.") || document.getElementById("app").textContent.includes("The existing sender was kept.")`,
    40000,
  );
  await page.fill("recipient", recipient);
  await page.click('[data-action="save-recipient"]');
  await page.wait(`document.getElementById("app").textContent.includes("recipient public key is saved")`);
  await page.heading("Where alerts go");

  let asked = false;
  for (let attempt = 0; attempt < 5; attempt += 1) {
    await page.click('[data-action="establish"]');
    await page.wait(
      `document.getElementById("app").textContent.includes("The conversation is established on the authority.") || document.getElementById("app").textContent.includes("The authority did not establish the conversation.") || document.getElementById("app").textContent.includes("The authority was asked.")`,
      60000,
    );
    const text = await page.text();
    if (
      text.includes("The conversation is established on the authority.") ||
      text.includes("The authority was asked.")
    ) {
      asked = true;
      break;
    }
    await delay(2000);
  }
  if (!asked) {
    throw new Error("the authority did not establish the conversation\n" + (await page.text()));
  }

  const deadline = Date.now() + 300000;
  while (Date.now() < deadline) {
    const heading = await page.eval(
      `document.getElementById("setup-heading") ? document.getElementById("setup-heading").textContent : ""`,
    );
    const enabled = await page.eval(
      `(() => { const node = document.querySelector('[data-action="send-test"]'); return Boolean(node && !node.disabled); })()`,
    );
    if (heading === "Test alert" && enabled) break;
    await delay(1000);
    await reopen(page);
  }
  await page.heading("Test alert");
  await page.click('[data-action="send-test"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("The test alert was sent because you asked.")`,
    30000,
  );

  const status = await api("/v1/operator/onboarding?project=" + project.id);
  const alertId = status.data.testAlertId || "";
  if (!alertId.startsWith("alt_")) {
    throw new Error("the page did not record a test alert");
  }
  if (status.data.monitoring !== "paused") {
    throw new Error("monitoring was " + status.data.monitoring);
  }
  if (status.data.conversationAuthority !== "established") {
    throw new Error("conversationAuthority was " + status.data.conversationAuthority);
  }

  if (!activate) {
    process.stdout.write(JSON.stringify({ alertId: alertId, monitoring: status.data.monitoring }) + "\n");
    return;
  }

  const acceptDeadline = Date.now() + 240000;
  while (Date.now() < acceptDeadline) {
    const latest = await api("/v1/operator/onboarding?project=" + project.id);
    const test = latest.data.test || {};
    if (test.relay === "accepted" && test.push === "accepted") break;
    await delay(1000);
    await reopen(page);
  }
  const accepted = await api("/v1/operator/onboarding?project=" + project.id);
  const test = accepted.data.test || {};
  if (test.relay !== "accepted" || test.push !== "accepted") {
    throw new Error(
      "test alert was not accepted on relay and push: " + JSON.stringify(test),
    );
  }

  const monitoringStepDeadline = Date.now() + 120000;
  while (Date.now() < monitoringStepDeadline) {
    const heading = await page.eval(
      `document.getElementById("setup-heading") ? document.getElementById("setup-heading").textContent : ""`,
    );
    if (heading === "Monitoring") break;
    await delay(1000);
    await reopen(page);
  }
  await page.heading("Monitoring", 30000);
  await page.wait(
    `(() => { const node = document.querySelector('[data-action="enable"]'); return Boolean(node && !node.disabled); })()`,
    60000,
  );
  await page.click('[data-action="enable"]');
  await page.wait(
    `location.pathname === "/dashboard" || document.getElementById("app").textContent.includes("Checks on")`,
    30000,
  );

  const enabledDeadline = Date.now() + 30000;
  let monitoring = "paused";
  while (Date.now() < enabledDeadline) {
    const latest = await api("/v1/operator/onboarding?project=" + project.id);
    monitoring = latest.data.monitoring || monitoring;
    if (monitoring === "enabled") break;
    await delay(500);
  }
  if (monitoring !== "enabled") {
    throw new Error("monitoring stayed " + monitoring);
  }
  process.stdout.write(JSON.stringify({ alertId: alertId, monitoring }) + "\n");
}

try {
  if (!base || !token || !chromeBin) {
    throw new Error("BASE_URL, OPERATOR_TOKEN, and CHROME are required");
  }
  if (!/^[0-9a-f]{64}$/.test(recipient)) throw new Error("RECIPIENT must be a 64-character public key");
  const launched = await launchChrome();
  await scenario(launched);
} catch (error) {
  console.error(redact(error instanceof Error ? error.stack || error.message : String(error)));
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
