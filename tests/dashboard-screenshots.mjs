// Captures the operator console as a reviewable set of screenshots: every
// section in both themes at 1440 x 900, the states an operator has to be able
// to tell apart, and every reference viewport. The images and an index go to
// artifacts/, which is not committed. Each view is captured twice and the two
// captures must be identical, so a view that depends on the time of day or on
// an animation fails here. With BEFORE_UI_DIR set to the interface of another
// commit, the same views are captured from it and the index says which views
// changed and by how much. It does not print the fixture token and it does
// not talk to production.

import { execFileSync } from "node:child_process";
import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { startFixtureServer } from "./dashboard-fixture-server.mjs";
import {
  Page,
  SECTIONS,
  VIEWPORTS,
  delay,
  launchChrome,
  openPage,
  redact,
  settle,
} from "./support/dashboard-harness.mjs";

const outDir = process.env.SCREENSHOT_DIR || "artifacts/dashboard-visual";
const beforeDir = process.env.BEFORE_UI_DIR || "";
const only = process.env.ONLY || "";

const OPEN = "/v1/incidents?status=open";
const CLOSED = "/v1/incidents?status=closed";
const SETTINGS = ["services", "alerts", "credentials", "installation", "history"];
const DESKTOP = [1440, 900];

const click = (key) => `document.querySelector('[data-key="${key}"]').click()`;

async function press(page, key) {
  await page.wait(`document.querySelector('[data-key="${key}"]') !== null`, 8000);
  await page.eval(click(key));
  await settle(page);
}

/* Holds what was read, then fails the named routes and refreshes, so the
   page shows values it can no longer confirm. */
function thenFail(fixture, routes) {
  return async (page, server) => {
    server.setFixture(fixture, { fail: routes });
    await press(page, "refresh");
  };
}

function views() {
  const list = [];
  const add = (group, id, view) =>
    list.push({ group, id, viewport: DESKTOP, theme: "light", ...view });

  /* Every section and every part of Settings, in both themes. */
  for (const theme of ["light", "dark"]) {
    for (const section of SECTIONS) {
      if (section === "settings") continue;
      add("Sections", section + "-" + theme, {
        page: section,
        fixture: "healthy",
        hash: section,
        theme,
      });
    }
    for (const part of SETTINGS) {
      add("Sections", "settings-" + part + "-" + theme, {
        page: "settings/" + part,
        fixture: "healthy",
        hash: "settings/" + part,
        theme,
      });
    }
  }

  /* The states an operator has to be able to tell apart. */
  for (const theme of ["light", "dark"]) {
    add("States", "signin-" + theme, {
      page: "sign-in",
      fixture: "healthy",
      theme,
      signedIn: false,
      wait: `document.querySelector('input[name="token"]') !== null`,
      state: "signed out",
    });
    add("States", "critical-overview-" + theme, {
      page: "overview",
      fixture: "critical",
      theme,
      state: "a monitor is down with an open critical incident",
    });
    add("States", "attention-overview-" + theme, {
      page: "overview",
      fixture: "attention-matrix",
      theme,
      state: "every kind of attention row, in order",
    });
    add("States", "critical-incidents-" + theme, {
      page: "incidents",
      fixture: "critical",
      hash: "incidents",
      theme,
      state: "open incident and timeline",
    });
    add("States", "delivery-notifications-" + theme, {
      page: "notifications",
      fixture: "delivery-matrix",
      hash: "notifications",
      theme,
      state: "queued, retrying, failed, accepted and dismissed alerts",
    });
    add("States", "stale-incidents-overview-" + theme, {
      page: "overview",
      fixture: "critical",
      theme,
      prepare: thenFail("critical", [OPEN, CLOSED]),
      state: "incident list last known, the latest read failed",
    });
    add("States", "stale-live-overview-" + theme, {
      page: "overview",
      fixture: "healthy",
      theme,
      prepare: thenFail("healthy", ["/v1/monitors$"]),
      state: "live monitoring last known, the latest live refresh failed",
    });
  }
  add("States", "loading", {
    page: "overview",
    fixture: "healthy",
    options: { delay: 4000 },
    wait: `document.getElementById("app").textContent.includes("Loading dashboard")`,
    state: "first read in flight",
  });
  add("States", "boot-failed", {
    page: "overview",
    fixture: "healthy",
    theme: "dark",
    options: { fail: ["/v1/monitors"] },
    wait: `document.querySelector('[data-key="refresh"]') !== null`,
    state: "first read failed, session kept",
  });
  add("States", "incidents-unavailable-overview", {
    page: "overview",
    fixture: "healthy",
    options: { fail: [OPEN, CLOSED] },
    state: "incident list never read",
  });
  add("States", "incidents-unavailable", {
    page: "incidents",
    fixture: "healthy",
    hash: "incidents",
    theme: "dark",
    options: { fail: [OPEN, CLOSED] },
    state: "incident list never read",
  });
  add("States", "stale-incidents", {
    page: "incidents",
    fixture: "critical",
    hash: "incidents",
    prepare: thenFail("critical", [OPEN, CLOSED]),
    state: "incident list last known, the latest read failed",
  });
  add("States", "incident-history-30d", {
    page: "incidents",
    fixture: "incident-history",
    hash: "incidents",
    prepare: async (page) => {
      await page.eval(`(() => {
        const range = [...document.querySelectorAll("button")].find((node) => /^30 d/.test(node.textContent.trim()));
        if (range) range.click();
      })()`);
      await settle(page);
    },
    state: "resolved history cut at its limit, 30-day timeline",
  });
  add("States", "delivery-overview", {
    page: "overview",
    fixture: "delivery-matrix",
    theme: "dark",
    state: "terminal delivery failures",
  });
  add("States", "delivery-partial-overview", {
    page: "overview",
    fixture: "delivery-matrix",
    options: { fail: ["/v1/outbox/failed"] },
    state: "failure totals unavailable, attempts current",
  });
  add("States", "delivery-unavailable-notifications", {
    page: "notifications",
    fixture: "delivery-matrix",
    hash: "notifications",
    theme: "dark",
    options: { fail: ["/v1/outbox/failed", "/v1/outbox/evidence"] },
    state: "no delivery evidence could be read",
  });
  add("States", "delivery-detail", {
    page: "notifications",
    fixture: "delivery-matrix",
    hash: "notifications",
    prepare: async (page) => {
      await page.eval(`document.querySelector('[data-key^="delivery-toggle:"]').click()`);
      await settle(page);
    },
    state: "one alert opened",
  });
  add("States", "monitor-detail-partial-history", {
    page: "monitors",
    fixture: "partial-history",
    hash: "monitors/sfs-web",
    theme: "dark",
    wait: `document.querySelector('[data-key="detail:sfs-web"] svg') !== null`,
    state: "detail with 12 of 90 days recorded",
  });
  add("States", "monitors-missing-history", {
    page: "monitors",
    fixture: "missing-history",
    hash: "monitors",
    state: "no daily history stored",
  });
  add("States", "monitors-paused", {
    page: "monitors",
    fixture: "paused",
    hash: "monitors",
    theme: "dark",
    state: "paused and maintenance",
  });
  add("States", "monitors-long-names", {
    page: "monitors",
    fixture: "long-names",
    hash: "monitors",
    state: "long names",
  });
  add("States", "monitors-large-inventory", {
    page: "monitors",
    fixture: "large-inventory",
    hash: "monitors",
    theme: "dark",
    state: "large inventory",
  });
  add("States", "security-coverage-gap", {
    page: "security",
    fixture: "coverage-gap",
    hash: "security",
    state: "coverage gap",
  });
  add("States", "security-many-findings", {
    page: "security",
    fixture: "many-findings",
    hash: "security",
    theme: "dark",
    state: "many services with partial coverage",
  });
  add("States", "system-partial", {
    page: "system",
    fixture: "healthy",
    hash: "system",
    options: { fail: ["/v1/status/transports", "/v1/diagnostics/monitors"] },
    state: "transport and heartbeat evidence unavailable",
  });
  add("States", "system-policy-violation", {
    page: "system",
    fixture: "healthy",
    hash: "system",
    theme: "dark",
    prepare: async (page) => {
      await page.eval(`(() => {
        const script = document.createElement("script");
        script.textContent = "void 0";
        document.head.appendChild(script);
      })()`);
      await delay(150);
      await press(page, "refresh");
    },
    state: "an injected inline script was blocked",
  });
  add("States", "alerts-readiness", {
    page: "settings/alerts",
    fixture: "readiness",
    hash: "settings/alerts",
    wait: `document.querySelector('[data-key^="channel:"]') !== null && !document.getElementById("app").textContent.includes("Loading")`,
    state: "ready, not ready, not configured and unable to verify",
  });
  add("States", "alerts-readiness-loading", {
    page: "settings/alerts",
    fixture: "readiness",
    hash: "settings/alerts",
    theme: "dark",
    options: { delay: { "/v1/operator/onboarding": 6000 } },
    wait: `document.querySelector('[data-key^="channel:"]') !== null`,
    settle: false,
    state: "readiness still loading",
  });
  add("States", "alerts-disabled", {
    page: "settings/alerts",
    fixture: "notifications",
    hash: "settings/alerts",
    wait: `document.querySelector('[data-key^="channel:"]') !== null && !document.getElementById("app").textContent.includes("Loading")`,
    state: "alerts turned off for the installation",
  });
  add("States", "route-form", {
    page: "settings/alerts",
    fixture: "healthy",
    hash: "settings/alerts",
    theme: "dark",
    prepare: (page) => press(page, "route:nostrmash"),
    state: "editing a route",
  });
  add("States", "monitor-form", {
    page: "settings/services",
    fixture: "healthy",
    hash: "settings/services",
    prepare: (page) => press(page, "edit:sfs-web"),
    state: "editing a monitor",
  });
  add("States", "settings-no-seal-key", {
    page: "settings/services",
    fixture: "healthy",
    hash: "settings/services",
    options: { refuse: { "/v1/operator/": [409, "seal_unconfigured"] } },
    state: "server without a catalog seal key",
  });
  add("States", "settings-new-install", {
    page: "settings/alerts",
    fixture: "new-install",
    hash: "settings/alerts",
    theme: "dark",
    wait: `document.querySelector('[data-key^="channel:"]') !== null && !document.getElementById("app").textContent.includes("Loading")`,
    state: "nothing saved yet",
  });
  add("States", "catalog-conflict", {
    page: "settings/services",
    fixture: "healthy",
    hash: "settings/services",
    options: { refuse: { "/v1/operator/monitors/pause": [409, "catalog publish conflict"] } },
    prepare: async (page) => {
      await page.eval(click("pause:sfs-web"));
      await page.wait(`document.body.textContent.includes("draft is kept")`);
    },
    state: "catalog conflict keeps the draft",
  });
  add("States", "mobile-nav", {
    page: "overview",
    fixture: "delivery-matrix",
    theme: "dark",
    viewport: [390, 844],
    prepare: async (page) => {
      await page.eval(click("mobile-nav"));
      await page.wait(`document.querySelector(".sheet") !== null`);
    },
    fullPage: false,
    state: "compact section menu on a phone",
  });
  add("States", "confirm-dialog", {
    page: "notifications",
    fixture: "delivery-matrix",
    hash: "notifications",
    prepare: async (page) => {
      await page.eval(click("dismiss-old"));
      await page.wait(`document.getElementById("confirm-dialog") !== null`);
    },
    fullPage: false,
    state: "confirmation before a consequential action",
  });
  add("States", "nav-collapsed", {
    page: "overview",
    fixture: "attention-matrix",
    theme: "dark",
    prepare: (page) => press(page, "collapse"),
    state: "navigation collapsed",
  });
  add("States", "empty", { page: "overview", fixture: "empty", state: "no monitor configured" });
  add("States", "read-token", {
    page: "overview",
    fixture: "read-only",
    theme: "dark",
    state: "signed in with the read token",
  });

  /* Every reference viewport. The narrowest two are shown in both themes. */
  for (const viewport of VIEWPORTS) {
    const [width, height] = viewport;
    if (width === 1440) continue;
    const themes = width <= 768 ? ["light", "dark"] : ["light"];
    for (const theme of themes) {
      for (const section of SECTIONS) {
        add("Viewports", section + "-" + theme + "-" + width, {
          page: section,
          fixture: "delivery-matrix",
          hash: section === "settings" ? "settings/alerts" : section,
          theme,
          viewport: [width, height],
          state: "delivery failures and an open incident",
        });
      }
    }
  }
  return list.filter((view) => !only || (view.group + " " + view.id).includes(only));
}

/* One view on one interface. Returns the image, or why there is none. */
async function capture(launched, server, view) {
  server.setFixture(view.fixture, view.options || {});
  const errors = [];
  let page = null;
  try {
    page = await openPage(launched, server.url + "/dashboard#" + (view.hash || "overview"), {
      signedIn: view.signedIn !== false,
      theme: view.theme,
      viewport: view.viewport,
      beforeNavigate: (opened) =>
        opened.on((method, params) => {
          if (method === "Runtime.exceptionThrown") {
            const detail = params.exceptionDetails;
            errors.push((detail.exception && detail.exception.description) || detail.text);
          }
        }),
    });
    if (view.wait) await page.wait(view.wait, 10000);
    else await page.wait(`document.querySelector(".shell") !== null`, 10000);
    if (view.settle !== false && !(view.options && view.options.delay)) await settle(page);
    if (view.prepare) await view.prepare(page, server);
    const [width, height] = view.viewport;
    const full = await page.eval(
      "Math.max(document.documentElement.scrollHeight, document.body.scrollHeight)",
    );
    const tall = view.fullPage !== false && full > height;
    if (tall) {
      await page.send("Emulation.setDeviceMetricsOverride", {
        width,
        height: Math.min(full, 6000),
        deviceScaleFactor: 1,
        mobile: width < 700,
      });
    }
    /* A blinking caret is the one thing on the page that moves. */
    await page.eval(`(() => {
      for (const node of document.querySelectorAll("input, textarea")) node.style.caretColor = "transparent";
    })()`);
    await page.eval(
      "new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))",
    );
    await delay(80);
    const first = await page.screenshot();
    await delay(150);
    const second = await page.screenshot();
    const facts = await page.eval(`({
      overflow: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      policy: Array.isArray(document.watchdogCsp) ? document.watchdogCsp.length : 0,
    })`);
    return {
      image: second,
      stable: first.equals(second),
      height: tall ? Math.min(full, 6000) : height,
      overflow: facts.overflow,
      policy: facts.policy,
      errors,
    };
  } catch (error) {
    return {
      image: null,
      problem: redact(error.message || error)
        .split("\n")[0]
        .slice(0, 200),
      errors,
    };
  } finally {
    if (page) await page.send("Page.close").catch(() => {});
  }
}

/* The share of pixels that differ between two images, counted in a blank
   page of the same browser so no image library is needed. */
async function difference(blank, before, after) {
  return blank.eval(`(async () => {
    const load = (data) => new Promise((resolve, reject) => {
      const image = new Image();
      image.onload = () => resolve(image);
      image.onerror = () => reject(new Error("image did not load"));
      image.src = "data:image/png;base64," + data;
    });
    const [a, b] = await Promise.all([load(${JSON.stringify(before.toString("base64"))}), load(${JSON.stringify(after.toString("base64"))})]);
    const width = Math.max(a.width, b.width);
    const height = Math.max(a.height, b.height);
    const pixels = (image) => {
      const canvas = new OffscreenCanvas(width, height);
      const context = canvas.getContext("2d");
      context.drawImage(image, 0, 0);
      return context.getImageData(0, 0, width, height).data;
    };
    const left = pixels(a);
    const right = pixels(b);
    let changed = 0;
    for (let index = 0; index < left.length; index += 4) {
      if (left[index] !== right[index] || left[index + 1] !== right[index + 1] || left[index + 2] !== right[index + 2] || left[index + 3] !== right[index + 3]) changed += 1;
    }
    return { changed: changed / (width * height), sameSize: a.width === b.width && a.height === b.height };
  })()`);
}

function git(args) {
  try {
    return execFileSync("git", args, { encoding: "utf8" }).trim();
  } catch {
    return "";
  }
}

const escape = (text) =>
  String(text).replace(
    /[&<>"]/g,
    (char) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[char],
  );

function indexHtml(index) {
  const rows = (group) =>
    index.views
      .filter((view) => view.group === group)
      .map((view) => {
        const image = (file, label) =>
          file
            ? `<a href="${escape(file)}"><img loading="lazy" src="${escape(file)}" alt="${escape(label + ": " + view.id)}"></a>`
            : `<p class="none">${escape(label)}: not captured</p>`;
        const change =
          view.changed === null || view.changed === undefined
            ? ""
            : view.changed === 0
              ? "unchanged"
              : (view.changed * 100).toFixed(1) +
                "% of pixels differ" +
                (view.sameSize ? "" : ", size differs");
        return `<tr>
<td><strong>${escape(view.id)}</strong><br>${escape(view.page)}<br>${escape(view.theme)} &middot; ${view.viewport[0]} &times; ${view.viewport[1]}${view.height > view.viewport[1] ? " (full page, " + view.height + " px)" : ""}<br>fixture ${escape(view.fixture)}${view.state ? "<br>" + escape(view.state) : ""}${change ? "<br>" + escape(change) : ""}${view.problem ? '<br><span class="bad">' + escape(view.problem) + "</span>" : ""}</td>
${index.before ? "<td>" + image(view.before, "before") + "</td>" : ""}
<td>${image(view.file, "after")}</td>
</tr>`;
      })
      .join("\n");
  const groups = [...new Set(index.views.map((view) => view.group))];
  return `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Watchdog console screenshots</title>
<style>
body { font: 14px/1.5 system-ui, sans-serif; margin: 24px; color: #191918; background: #f4f3ee; }
table { border-collapse: collapse; width: 100%; }
td { vertical-align: top; padding: 12px; border-top: 1px solid #cfcdc4; }
td:first-child { width: 260px; }
img { max-width: 100%; max-height: 520px; border: 1px solid #cfcdc4; }
.bad { color: #a4261d; }
.none { color: #6b6a64; }
</style>
<h1>Watchdog console screenshots</h1>
<p>Commit ${escape(index.commit || "unknown")}${index.dirty ? " with uncommitted changes" : ""}. ${index.views.length} views. ${escape(index.browser)}. Fixed clock ${escape(index.clock)}, UTC, en-US, reduced motion.${index.before ? " Before: " + escape(index.before) + "." : ""}</p>
${groups.map((group) => `<h2>${escape(group)}</h2>\n<table>\n${rows(group)}\n</table>`).join("\n")}
</html>
`;
}

let launched = null;
const servers = [];
try {
  if (!process.env.CHROME) throw new Error("CHROME is required");
  await rm(outDir, { recursive: true, force: true });
  await mkdir(join(outDir, "after"), { recursive: true });
  if (beforeDir) await mkdir(join(outDir, "before"), { recursive: true });
  const after = await startFixtureServer({
    fixture: "healthy",
    uiDir: process.env.WATCHDOG_UI_DIR || "",
  });
  servers.push(after);
  const before = beforeDir
    ? await startFixtureServer({ fixture: "healthy", uiDir: beforeDir })
    : null;
  if (before) servers.push(before);
  launched = await launchChrome();
  const created = await launched.browser.send("Target.createTarget", { url: "about:blank" });
  const attached = await launched.browser.send("Target.attachToTarget", {
    targetId: created.targetId,
    flatten: true,
  });
  const blank = new Page(launched.browser, attached.sessionId);
  await blank.send("Runtime.enable");

  const index = {
    commit: git(["rev-parse", "HEAD"]),
    dirty:
      git(["status", "--porcelain", "--", "frontend", "crates/watchdog-engine/src/ui", "tests"]) !==
      "",
    before: beforeDir ? process.env.BEFORE_LABEL || beforeDir : "",
    browser: launched.version,
    clock: "2026-12-19T12:00:00Z",
    views: [],
  };
  const problems = [];
  for (const view of views()) {
    const shot = await capture(launched, after, view);
    const entry = {
      id: view.id,
      group: view.group,
      page: view.page,
      theme: view.theme,
      viewport: view.viewport,
      fixture: view.fixture,
      state: view.state || "",
      file: null,
      height: shot.height || view.viewport[1],
      before: null,
      changed: null,
    };
    if (shot.image) {
      entry.file = "after/" + view.id + ".png";
      await writeFile(join(outDir, entry.file), shot.image);
      if (!shot.stable) problems.push(view.id + ": two captures differ");
      if (shot.overflow > 1) problems.push(view.id + ": " + shot.overflow + " px too wide");
      if (shot.policy > 0 && view.id !== "system-policy-violation")
        problems.push(view.id + ": a policy violation was recorded");
      if (shot.errors.length) problems.push(view.id + ": the page threw: " + shot.errors[0]);
    } else {
      entry.problem = shot.problem;
      problems.push(view.id + ": " + shot.problem);
    }
    if (before) {
      const old = await capture(launched, before, view);
      if (old.image) {
        entry.before = "before/" + view.id + ".png";
        await writeFile(join(outDir, entry.before), old.image);
        if (shot.image) {
          const result = await difference(blank, old.image, shot.image);
          entry.changed = result.changed;
          entry.sameSize = result.sameSize;
        }
      }
    }
    index.views.push(entry);
  }
  await writeFile(join(outDir, "index.json"), JSON.stringify(index, null, 2) + "\n");
  await writeFile(join(outDir, "index.html"), indexHtml(index));
  const changed = index.views.filter((view) => view.changed).length;
  process.stdout.write(
    "dashboard-screenshots: " +
      index.views.filter((view) => view.file).length +
      " of " +
      index.views.length +
      " views captured in " +
      outDir +
      (before ? ", " + changed + " differ from before" : "") +
      "\n",
  );
  if (problems.length) {
    process.stdout.write(problems.map((problem) => "FAIL " + problem).join("\n") + "\n");
    process.exitCode = 1;
  }
} catch (error) {
  console.error(redact(error));
  process.exitCode = 1;
} finally {
  if (launched) await launched.close();
  for (const server of servers) server.server.close();
}
