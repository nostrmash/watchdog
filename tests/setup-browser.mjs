// Clicks through /setup in Chrome. The test alert button stays disabled, and
// monitoring stays paused, because this fixture has no conversation authority.
// It does not send an alert and it does not print the seal key.

import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const runtime = process.env.WATCHDOG_RUNTIME;
const base = process.env.BASE_URL;
const token = process.env.OPERATOR_TOKEN;
const chromeBin = process.env.CHROME;
const seal = process.env.CATALOG_SEAL_KEY || "";

const direct = {
  id: "browser-orders",
  name: "Browser orders",
  monitor: "browser-orders-web",
  monitorName: "Browser orders web",
  url: "https://1.1.1.1/health",
  recipient: "ab".repeat(32),
};
const grouped = {
  id: "browser-group",
  name: "Browser group",
  monitor: "browser-group-web",
  monitorName: "Browser group web",
  url: "https://1.1.1.1/health",
  recipient: "cd".repeat(32),
  groupName: "Alerts",
};

let server = null;
let serverLog = "";
let chrome = null;
let chromeDir = "";

function redact(text) {
  return seal ? String(text).split(seal).join("[redacted]") : String(text);
}

function remember(chunk) {
  serverLog = (serverLog + chunk.toString()).slice(-12000);
}

async function processTree(pid) {
  const listed = await new Promise((resolve) => {
    const probe = spawn("pgrep", ["-P", String(pid)], { stdio: ["ignore", "pipe", "ignore"] });
    let out = "";
    probe.stdout.on("data", (chunk) => {
      out += chunk.toString();
    });
    probe.on("close", () => resolve(out));
  });
  const children = listed
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
  const nested = [];
  for (const child of children) nested.push(...(await processTree(Number(child))));
  return [...nested, pid];
}

async function signalTree(pid, signal) {
  for (const id of await processTree(pid)) {
    try {
      process.kill(id, signal);
    } catch {
      /* The process has already exited. */
    }
  }
}

async function stopServer() {
  if (!server || server.exitCode !== null) {
    server = null;
    return;
  }
  const pid = server.pid;
  const closed = new Promise((resolve) => server.once("close", resolve));
  await signalTree(pid, "SIGTERM");
  const finished = await Promise.race([closed.then(() => true), delay(8000).then(() => false)]);
  if (!finished) await signalTree(pid, "SIGKILL");
  await Promise.race([closed, delay(2000)]);
  server = null;
}

function startServer() {
  serverLog = "";
  if (runtime === "native") {
    server = spawn(process.env.WATCHDOG_BIN, [], {
      env: {
        LISTEN_ADDR: process.env.LISTEN_ADDR,
        DATABASE_PATH: process.env.DATABASE_PATH,
        OPERATOR_TOKEN: token,
        CATALOG_SEAL_KEY: seal,
        WATCHDOG_ENABLED: "false",
        ALERTS_ENABLED: "false",
        PATH: process.env.PATH,
      },
      stdio: ["ignore", "pipe", "pipe"],
    });
  } else {
    server = spawn(
      "npx",
      [
        "--yes",
        "wrangler@4.166.0",
        "dev",
        "--test-scheduled",
        "--config",
        process.env.WATCHDOG_WORKER_CONFIG,
        "--port",
        process.env.WATCHDOG_PORT,
        "--ip",
        "127.0.0.1",
        "--persist-to",
        process.env.WATCHDOG_PERSIST,
      ],
      {
        detached: true,
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
  }
  server.stdout.on("data", remember);
  server.stderr.on("data", remember);
  server.on("error", (error) => remember(String(error)));
}

async function waitHealth() {
  const deadline = Date.now() + (runtime === "worker" ? 90000 : 30000);
  let last = "";
  while (Date.now() < deadline) {
    if (server && server.exitCode !== null) {
      throw new Error("the server exited\n" + redact(serverLog));
    }
    try {
      const response = await globalThis.fetch(base + "/healthz");
      if (response.ok) return;
      last = String(response.status);
    } catch (error) {
      last = error instanceof Error ? error.message : "unreachable";
    }
    await delay(250);
  }
  throw new Error("the server did not answer /healthz (" + last + ")\n" + redact(serverLog));
}

async function api(path) {
  const response = await globalThis.fetch(base + path, {
    headers: { authorization: "Bearer " + token },
  });
  const data = await response.json().catch(() => ({}));
  return { status: response.status, data };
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
      const text = result.exceptionDetails.text || "page error";
      throw new Error(text);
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

  async reload(name) {
    await this.eval("window.__watchdogSetup = 1");
    await this.send("Page.reload", { ignoreCache: true });
    await this.wait(
      `window.__watchdogSetup !== 1 && document.getElementById("setup-heading") && document.getElementById("setup-heading").textContent === ${JSON.stringify(name)}`,
    );
  }
}

async function launchChrome() {
  chromeDir = await mkdtemp(join(tmpdir(), "watchdog-setup-"));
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
    browser,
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

async function saveProject(page, project) {
  await page.heading("Service");
  await page.fill("project", project.id);
  await page.fill("name", project.name);
  await page.click('[data-action="save-project"]');
  await page.wait(`document.querySelector('[data-project="${project.id}"]')`);
  await page.heading("Service");
}

async function saveTarget(page, project) {
  await page.heading("Service");
  await page.fill("monitor", project.monitor);
  await page.fill("monitorName", project.monitorName);
  await page.fill("url", project.url);
  await page.click('[data-action="save-target"]');
  await page.wait(`document.querySelector('[data-monitor="${project.monitor}"]')`);
  await page.heading("Service");
}

async function saveCheck(page, interval) {
  await page.fill("interval", String(interval));
  await page.fill("failure", "3");
  await page.fill("recovery", "2");
  await page.click('[data-action="save-check"]');
  await page.wait(`document.querySelector('[data-ready="check"]')`);
  await page.heading("Where alerts go");
  await page.wait(`document.getElementById("app").textContent.includes("dedicated sender")`, 40000);
}

async function assertNotEstablished(page, projectId) {
  const text = await page.text();
  if (text.includes("The conversation is established on the authority.")) {
    throw new Error("the page claimed the conversation was established\n" + text);
  }
  const status = await api("/v1/operator/onboarding?project=" + projectId);
  if (status.data.conversationAuthority === "established") {
    throw new Error(projectId + " conversationAuthority was established");
  }
  if (status.data.monitoring !== "paused") {
    throw new Error(projectId + " monitoring was " + status.data.monitoring);
  }
  if (status.data.testAlertId) throw new Error(projectId + " already had a test alert");
}

async function scenario(session) {
  const statusPage = await globalThis.fetch(base + "/status");
  if (statusPage.status !== 404) {
    throw new Error("the public status page answered " + statusPage.status);
  }

  const page = await session.open("/setup");
  await page.wait(
    `document.getElementById("app").textContent.includes("does not send a test alert until you press") && document.getElementById("app").textContent.includes("Enable monitoring") && document.getElementById("app").textContent.includes("Physical phone delivery is separate")`,
  );
  await signIn(page);
  await saveProject(page, direct);
  await page.reload("Service");
  await saveTarget(page, direct);
  await saveCheck(page, 90);

  const other = await session.open("/setup?project=" + direct.id);
  await signIn(other);
  await other.heading("Where alerts go");
  await other.click('[data-step="project"]');
  await other.heading("Service");
  await other.fill("interval", "120");
  await other.click('[data-action="save-check"]');
  await other.wait(
    `document.querySelector('[data-key="interval"]') && document.querySelector('[data-key="interval"]').value === "120" || document.getElementById("setup-heading").textContent === "Where alerts go"`,
  );
  await other.heading("Where alerts go");

  await page.click('[data-step="project"]');
  await page.heading("Service");
  await page.fill("interval", "75");
  await page.click('[data-action="save-check"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("The catalog changed in another session") && document.getElementById("app").textContent.includes("The edit was not applied.") && document.querySelector('[data-key="interval"]') && document.querySelector('[data-key="interval"]').value === "120"`,
  );

  await page.send("Network.emulateNetworkConditions", {
    offline: true,
    latency: 0,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
  await page.fill("recovery", "9");
  await page.click('[data-action="save-check"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("The server could not be reached. Nothing was changed.")`,
  );
  await page.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 0,
    downloadThroughput: -1,
    uploadThroughput: -1,
  });
  const kept = await api("/v1/operator/onboarding?project=" + direct.id);
  if (kept.data.intervalSeconds !== 120 || kept.data.recoveryThreshold !== 2) {
    throw new Error("a failed save changed the check: " + JSON.stringify(kept.data));
  }

  await page.click('[data-step="sender"]');
  await page.heading("Where alerts go");
  await page.wait(
    `document.querySelector('[data-action="generate-sender"]') && !document.querySelector('[data-action="generate-sender"]').disabled`,
    40000,
  );
  await page.click('[data-action="generate-sender"]');
  await page.heading("Where alerts go", 40000);
  await page.click('[data-step="sender"]');
  await page.heading("Where alerts go");
  await page.wait(
    `document.querySelector('[data-action="generate-sender"]') && !document.querySelector('[data-action="generate-sender"]').disabled`,
    40000,
  );
  await page.click('[data-action="generate-sender"]');
  await page.wait(
    `document.getElementById("setup-heading").textContent === "Where alerts go" && document.querySelector('.setup-card').getAttribute('data-busy') !== 'true' && document.getElementById("app").textContent.includes("The existing sender was kept.")`,
    40000,
  );
  await page.fill("recipient", direct.recipient);
  await page.click('[data-action="save-recipient"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("recipient public key is saved")`,
  );
  await page.heading("Where alerts go");
  await page.click('[data-action="establish"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("The authority did not establish the conversation.") && document.getElementById("app").textContent.includes("Ordinary alerts stay paused.")`,
  );
  await assertNotEstablished(page, direct.id);

  await page.click('[data-step="test"]');
  await page.heading("Test alert");
  const sendDisabled = await page.eval(
    `document.querySelector('[data-action="send-test"]').disabled`,
  );
  if (sendDisabled !== true) throw new Error("Send the test alert was enabled");
  await page.wait(
    `document.querySelector('[data-delivery="relay"]').textContent.includes("not sent") && document.querySelector('[data-delivery="phone"]').textContent.includes("Physical phone delivery is separate and was not observed.")`,
  );

  await page.reload("Where alerts go");

  await page.click('[data-step="enable"]');
  await page.heading("Monitoring");
  const enableDisabled = await page.eval(
    `document.querySelector('[data-action="enable"]').disabled`,
  );
  if (enableDisabled !== true)
    throw new Error("Enable monitoring was enabled before an accepted test");
  await page.click('[data-action="override"]');
  await page.wait(`!document.querySelector('[data-action="enable-override"]').disabled`);
  await page.click('[data-action="enable-override"]');
  await page.wait(`document.getElementById("app").textContent.includes("alerts_not_ready")`);
  await assertNotEstablished(page, direct.id);

  const evidence = await api("/v1/outbox/evidence");
  const deliveries = evidence.data.deliveries || [];
  if (deliveries.some((row) => String(row.monitorId || "").startsWith("test-"))) {
    throw new Error("a test alert was sent: " + JSON.stringify(deliveries));
  }

  await page.click('[data-step="project"]');
  await saveProject(page, grouped);
  await saveTarget(page, grouped);
  await saveCheck(page, 90);
  await page.wait(
    `document.querySelector('[data-action="generate-sender"]') && !document.querySelector('[data-action="generate-sender"]').disabled`,
    40000,
  );
  await page.click('[data-action="generate-sender"]');
  await page.wait(
    `document.getElementById("setup-heading").textContent === "Where alerts go" && document.querySelector('.setup-card').getAttribute('data-busy') !== 'true' && document.getElementById("app").textContent.includes("The existing sender was kept.")`,
    40000,
  );
  await page.eval(
    `(() => { document.querySelector('input[name="conversation"][value="group"]').click(); return true; })()`,
  );
  await page.wait(`document.querySelector('[data-key="groupName"]')`);
  await page.fill("groupName", grouped.groupName);
  await page.fill("recipient", grouped.recipient);
  await page.click('[data-action="save-recipient"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("recipient public key is saved")`,
  );
  await page.heading("Where alerts go");
  if (!(await page.text()).includes("A group name saved only here is not a conversation.")) {
    throw new Error(
      "group setup did not say a saved name is not a conversation\n" + (await page.text()),
    );
  }
  await page.click('[data-action="establish"]');
  await page.wait(
    `document.getElementById("app").textContent.includes("The authority did not establish the group.") && document.getElementById("app").textContent.includes("A group saved only here is not ready.")`,
  );
  await assertNotEstablished(page, grouped.id);
  const groupStatus = await api("/v1/operator/onboarding?project=" + grouped.id);
  if (groupStatus.data.conversation !== "group" || groupStatus.data.groupName !== "Alerts") {
    throw new Error("the group route was not saved: " + JSON.stringify(groupStatus.data));
  }

  await stopServer();
  startServer();
  await waitHealth();
  const resumed = await session.open("/setup?project=" + direct.id);
  await signIn(resumed);
  await resumed.heading("Where alerts go");
  await resumed.click('[data-step="sender"]');
  await resumed.heading("Where alerts go");
  const recipient = await resumed.eval(`document.querySelector('[data-key="recipient"]').value`);
  if (recipient !== direct.recipient) {
    throw new Error("reload after restart lost the recipient: " + recipient);
  }
  const groupPage = await session.open("/setup?project=" + grouped.id);
  await signIn(groupPage);
  await groupPage.heading("Where alerts go");
  await assertNotEstablished(groupPage, grouped.id);
  await groupPage.click('[data-step="sender"]');
  await groupPage.wait(
    `document.querySelector('[data-key="groupName"]') && document.querySelector('[data-key="groupName"]').value === "Alerts"`,
  );
}

const session = { browser: null };
try {
  if (runtime !== "native" && runtime !== "worker") throw new Error("WATCHDOG_RUNTIME is required");
  startServer();
  await waitHealth();
  const launched = await launchChrome();
  session.browser = launched.browser;
  session.open = launched.open;
  await scenario(session);
  console.log("setup browser test passed (" + runtime + ")");
} catch (error) {
  console.error(redact(error instanceof Error ? error.stack || error.message : String(error)));
  process.exitCode = 1;
} finally {
  await stopServer();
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
