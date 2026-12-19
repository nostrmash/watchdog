// Walks the operator console in Chrome against a real server the caller
// already started: the real routes, the real content security policy and the
// real sign-in. The fixture suites cover the states a fresh server cannot
// reach. This script does not print the operator token and it does not start
// a server.

import {
  SECTIONS,
  VIEWPORTS,
  expect,
  launchChrome,
  openPage,
  settle,
  snapshot,
} from "./support/dashboard-harness.mjs";

const base = process.env.BASE_URL;
const token = process.env.OPERATOR_TOKEN;

const HEADINGS = {
  overview: "Posture",
  monitors: "Monitors",
  incidents: "Open incidents",
  security: "Vendor security coverage",
  notifications: "Delivery evidence",
  system: "Watchdog diagnostics",
  settings: "Services",
};

function headingShown(text) {
  return `[...document.querySelectorAll("h2")].some((node) => node.textContent.startsWith(${JSON.stringify(text)}))`;
}

async function type(page, selector, value) {
  const typed = await page.eval(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)});
    if (!input) return false;
    input.focus();
    input.value = "";
    for (const char of ${JSON.stringify(value)}) {
      input.value += char;
      if (input.setSelectionRange) input.setSelectionRange(input.value.length, input.value.length);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
    return true;
  })()`);
  expect(typed, "no input matches " + selector);
}

async function refuseWrongToken(page) {
  await page.wait(`document.querySelector('input[name="token"]')`);
  await type(page, 'input[name="token"]', "not-the-operator-token");
  await page.eval(`document.querySelector('form button[type="submit"]').click()`);
  await page.wait(`document.querySelector(".signin .notice.bad") !== null`, 30000);
  const state = await page.eval(`({
    shell: document.querySelector(".shell") !== null,
    stored: sessionStorage.getItem("watchdog.token"),
    field: document.querySelector('input[name="token"]') !== null,
  })`);
  expect(!state.shell && state.field, "a wrong token opened the console");
  expect(!state.stored, "a refused token was kept in the session");
}

async function signIn(page) {
  await type(page, 'input[name="token"]', token);
  await page.eval(`document.querySelector('form button[type="submit"]').click()`);
  await page.wait(`document.querySelector(".shell") !== null`, 30000);
  await page.wait(headingShown(HEADINGS.overview), 30000);
  await page.wait(`document.querySelector(".banner") !== null`);
  const branded = await page.eval(
    `Boolean(document.querySelector('img[src="/assets/v1/compact-dark.svg"], img[src="/assets/v1/lockup-dark.svg"], img[src="/assets/v1/compact-light.svg"], img[src="/assets/v1/lockup-light.svg"]'))`,
  );
  expect(branded, "the canonical Watchdog logo was not rendered");
  await page.wait(`document.fonts.check("14px Geist")`, 10000);
  await settle(page);
}

async function policy(page) {
  const header = await page.eval(
    `fetch("/dashboard").then((response) => response.headers.get("content-security-policy") || "")`,
  );
  expect(/default-src 'none'/.test(header), "the policy does not start from nothing", header);
  expect(/script-src 'sha256-/.test(header), "scripts are not allowed by hash", header);
  expect(!/unsafe-inline|unsafe-eval|\*/.test(header), "the policy was weakened", header);
  const recorded = await page.eval(
    `Array.isArray(document.watchdogCsp) ? document.watchdogCsp.length : -1`,
  );
  expect(recorded === 0, "the console recorded " + recorded + " policy violations");
}

async function sections(page) {
  for (const section of SECTIONS) {
    await page.eval(`document.querySelector('nav a[href="#${section}"]').click()`);
    await page.wait(`location.hash === "#${section}"`);
    await page.wait(headingShown(HEADINGS[section]));
    await settle(page);
    const seen = await snapshot(page);
    const label = section.charAt(0).toUpperCase() + section.slice(1);
    expect(seen.title === label, section + " is titled " + seen.title);
    const current = Object.keys(seen.nav).filter((id) => seen.nav[id].current);
    expect(
      current.length === 1 && current[0] === section,
      section + " is not the one current navigation link",
      current,
    );
    const documentTitle = await page.eval("document.title");
    expect(documentTitle.startsWith(label), section + " has the page title " + documentTitle);
  }
}

/* A fresh server has read its own incident list. What the console says must
   be what the API returned, and the list must say whether it was cut. */
async function incidents(page) {
  const api = await page.eval(`(async () => {
    const response = await fetch("/v1/incidents?status=open&limit=100", {
      headers: { authorization: "Bearer " + sessionStorage.getItem("watchdog.token") },
    });
    const data = await response.json();
    return { ok: response.ok, open: data.incidents.length, truncated: data.truncated, limit: data.limit };
  })()`);
  expect(api.ok, "the open incident list could not be read");
  expect(api.truncated === false, "the incident list does not report whether it was cut", api);
  expect(api.limit === 100, "the incident list does not report its limit", api);
  await page.eval(`location.hash = "incidents"`);
  await page.wait(headingShown(HEADINGS.incidents));
  await settle(page);
  const seen = await snapshot(page);
  const badge = seen.nav.incidents.badge.replace(/,.*$/, "");
  expect(
    api.open === 0 ? badge === "" : badge === String(api.open),
    "the Incidents badge says " + JSON.stringify(badge) + " for " + api.open + " open",
  );
}

async function monitors(page) {
  await page.eval(`location.hash = "monitors/sfs-web"`);
  await page.wait(
    `document.querySelector('[data-key="toggle:sfs-web"][aria-expanded="true"]') !== null`,
    15000,
  );
  await page.eval(`location.hash = "monitors"`);
  await page.wait(`location.hash === "#monitors"`);
  await page.wait(`document.querySelector('[data-key="monitor-filter"]') !== null`);
  await type(page, '[data-key="monitor-filter"]', "sfs");
  /* Each keystroke redraws the page. The field keeps its text and the focus. */
  const field = await page.eval(`(() => {
    const input = document.querySelector('[data-key="monitor-filter"]');
    return { value: input.value, focused: document.activeElement === input };
  })()`);
  expect(
    field.value === "sfs" && field.focused,
    "the monitor filter lost its text or focus",
    field,
  );
  await type(page, '[data-key="monitor-filter"]', "");
  await page.eval(`(() => {
    const input = document.querySelector('[data-key="monitor-filter"]');
    input.value = "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
}

async function layout(page) {
  for (const [width, height] of [[360, 800], ...VIEWPORTS]) {
    await page.setViewport(width, height);
    for (const section of ["overview", "monitors"]) {
      await page.eval(`location.hash = ${JSON.stringify(section)}`);
      await page.wait(headingShown(HEADINGS[section]));
      await settle(page);
      const fits = await page.eval(
        `document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1`,
      );
      expect(fits, section + " overflows at " + width);
    }
    const strips = await page.eval(`(() => {
      const cells = [...document.querySelectorAll("td.uptime")];
      return cells.map((cell) => {
        const box = cell.getBoundingClientRect();
        const bars = cell.querySelector(".bars");
        if (!bars) return null;
        const graphic = bars.getBoundingClientRect();
        const marks = [...bars.querySelectorAll(".bar")];
        return {
          marks: marks.length,
          visible: marks.filter((mark) => mark.getBoundingClientRect().width >= 0.4).length,
          inside: graphic.right <= box.right + 1 && graphic.left >= box.left - 1,
        };
      }).filter(Boolean);
    })()`);
    for (const strip of strips) {
      expect(
        strip.marks === 90 && strip.visible === 90 && strip.inside,
        "an uptime strip leaves its cell at " + width,
        strip,
      );
    }
  }
  await page.setViewport(1440, 900);
}

/* Starts a maintenance window on the isolated server, then walks to the
   confirmation that would end it and cancels. */
async function maintenance(page) {
  const started = await page.eval(`(async () => {
    const response = await fetch("/v1/monitors/sfs-web/maintenance", {
      method: "POST",
      headers: {
        authorization: "Bearer " + sessionStorage.getItem("watchdog.token"),
        "content-type": "application/json",
      },
      body: JSON.stringify({ minutes: 30 }),
    });
    return response.ok;
  })()`);
  expect(started, "the maintenance window was not started");
  await page.eval(`location.hash = "monitors/sfs-web"`);
  await page.wait(`document.querySelector('[data-key="toggle:sfs-web"]') !== null`);
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await page.wait(`document.querySelector('[data-key^="maintenance-end:"]') !== null`);
  await page.eval(`document.querySelector('[data-key^="maintenance-end:"]').click()`);
  await page.wait(
    `document.getElementById("confirm-dialog") && document.getElementById("confirm-dialog").open`,
  );
  await page.eval(`document.querySelector('[data-key="confirm-cancel"]').click()`);
  await page.wait(`!document.getElementById("confirm-dialog")`);
  await page.wait(`document.querySelector('[data-key^="maintenance-end:"]') !== null`);
}

/* An unsaved route survives a refresh, and the old address of the settings
   still opens them. Nothing is saved. */
async function settings(page) {
  await page.eval(`location.hash = "admin"`);
  await page.wait(headingShown("Alert channels"));
  await page.eval(`location.hash = "settings/alerts"`);
  await page.wait(`document.querySelector('[data-key^="route:"]') !== null`);
  await settle(page);
  await page.eval(`document.querySelector('[data-key^="route:"]').click()`);
  await page.wait(`document.querySelector('[data-key="manage:recipient"]') !== null`);
  await type(page, '[data-key="manage:recipient"]', "npub1example");
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await settle(page);
  const kept = await page.eval(`(() => {
    const input = document.querySelector('[data-key="manage:recipient"]');
    return input ? input.value : null;
  })()`);
  expect(kept === "npub1example", "a refresh discarded the unsaved route", kept);
  await page.eval(`document.querySelector('[data-key="route-cancel"]').click()`);
  await page.wait(`document.querySelector('[data-key="manage:recipient"]') === null`);
  for (const part of ["services", "credentials", "installation", "history"]) {
    await page.eval(`location.hash = "settings/${part}"`);
    await page.wait(
      `location.hash === "#settings/${part}" && (document.querySelector('nav[aria-label="Settings"] a[aria-current="page"]') || {}).hash === "#settings/${part}"`,
    );
    await settle(page);
    const failed = await page.eval(`document.querySelectorAll(".notice.bad, .banner.bad").length`);
    expect(failed === 0, "settings/" + part + " shows a failure on a healthy server");
  }
}

let launched = null;
try {
  if (!base || !token || !process.env.CHROME) {
    throw new Error("BASE_URL, OPERATOR_TOKEN, and CHROME are required");
  }
  launched = await launchChrome();
  const page = await openPage(launched, base + "/dashboard", { frozenClock: false });
  const steps = [
    ["a wrong token is refused", refuseWrongToken],
    ["sign-in", signIn],
    ["the policy holds and nothing violated it", policy],
    ["seven sections", sections],
    ["incident list", incidents],
    ["monitor detail and filter", monitors],
    ["widths", layout],
    ["maintenance confirmation", maintenance],
    ["settings", settings],
    ["the policy still holds", policy],
  ];
  for (const [name, step] of steps) {
    try {
      await step(page);
    } catch (error) {
      throw new Error(name + ": " + ((error && error.message) || error), { cause: error });
    }
    process.stdout.write("ok " + name + "\n");
  }
  process.stdout.write("dashboard-browser-ok\n");
} catch (error) {
  const message = String((error && error.stack) || error);
  console.error(token ? message.split(token).join("[redacted]") : message);
  process.exitCode = 1;
} finally {
  if (launched) await launched.close();
}
