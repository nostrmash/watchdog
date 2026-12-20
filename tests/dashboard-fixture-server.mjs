// Serves the embedded dashboard against deterministic fixtures. It never
// prints the fixture token and it does not talk to production.

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FIXTURE_TOKEN, fixture } from "./fixtures/dashboard/states.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const assets = join(root, "crates/watchdog-engine/ui-assets");
const THEME_BOOT =
  '(function(){try{var p=localStorage.getItem("watchdog.theme");if(p!=="light"&&p!=="dark")p="system";document.documentElement.setAttribute("data-theme",p);document.documentElement.style.colorScheme=p==="system"?"light dark":p;}catch(e){}})();';

function sha256Base64(text) {
  return createHash("sha256").update(text).digest("base64");
}

/* The sources the Rust engine embeds, read from `uiDir`. A measurement of an
   earlier commit points `uiDir` at a worktree of that commit. */
export function pageSources(uiDir) {
  const ui = uiDir || join(root, "crates/watchdog-engine/src/ui");
  const style = readFileSync(join(ui, "app.css"), "utf8");
  const core =
    readFileSync(join(ui, "logic.js"), "utf8") + "\n" + readFileSync(join(ui, "core.js"), "utf8");
  /* The model is its own file from this change on. An earlier commit has none. */
  const model = join(ui, "model.js");
  const dashboard =
    (existsSync(model) ? readFileSync(model, "utf8") + "\n" : "") +
    readFileSync(join(ui, "dashboard.js"), "utf8");
  return { style, core, dashboard };
}

function compiledConsoleDir(uiDir) {
  if (uiDir && existsSync(join(uiDir, ".vite/manifest.json"))) return uiDir;
  if (uiDir) return null;
  return join(root, "crates/watchdog-engine/ui-dist");
}

function consoleManifest(uiDir) {
  const dir = compiledConsoleDir(uiDir);
  if (!dir) return null;
  const file = join(dir, ".vite/manifest.json");
  if (!existsSync(file)) return null;
  const manifest = JSON.parse(readFileSync(file, "utf8"));
  const entry = manifest["index.html"];
  if (!entry || !entry.file || !entry.css || !entry.css[0]) return null;
  return {
    script: "/assets/console/" + entry.file,
    style: "/assets/console/" + entry.css[0],
    styles: entry.css.map((file) => "/assets/console/" + file),
    dir,
  };
}

function consoleAssetName(pathname) {
  if (!pathname.startsWith("/assets/console/")) return null;
  const name = pathname.slice("/assets/console/".length);
  if (!name || name.includes("..") || name.startsWith("/") || name.includes("\\")) return null;
  return name;
}

function consoleContentType(name) {
  if (name.endsWith(".css")) return "text/css; charset=utf-8";
  if (name.endsWith(".js")) return "text/javascript; charset=utf-8";
  if (name.endsWith(".svg")) return "image/svg+xml";
  if (name.endsWith(".png")) return "image/png";
  if (name.endsWith(".woff2")) return "font/woff2";
  if (name.endsWith(".json") || name.endsWith(".map")) return "application/json";
  return "application/octet-stream";
}

export function pageHtml(uiDir) {
  const compiled = consoleManifest(uiDir);
  if (compiled) {
    const policy =
      "default-src 'none'; script-src 'sha256-" +
      sha256Base64(THEME_BOOT) +
      "' 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    const html =
      '<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n' +
      '<meta name="viewport" content="width=device-width, initial-scale=1">\n' +
      '<meta name="color-scheme" content="light dark">\n' +
      '<meta name="robots" content="noindex">\n' +
      "<title>Watchdog</title>\n" +
      '<link rel="icon" href="/favicon.svg" type="image/svg+xml">\n' +
      '<link rel="icon" href="/favicon.ico" sizes="any">\n' +
      '<link rel="apple-touch-icon" href="/apple-touch-icon.png">\n' +
      "<script>" +
      THEME_BOOT +
      "</script>\n" +
      compiled.styles.map((href) => '<link rel="stylesheet" href="' + href + '">').join("\n") +
      '\n</head>\n<body data-view="operator">\n' +
      '<noscript><p class="notice warn">This page needs JavaScript.</p></noscript>\n' +
      '<div id="app"></div>\n<script type="module" src="' +
      compiled.script +
      '"></script>\n</body>\n</html>\n';
    return { html, policy, compiled };
  }
  const { style, core, dashboard } = pageSources(uiDir);
  const policy =
    "default-src 'none'; script-src 'sha256-" +
    sha256Base64(THEME_BOOT) +
    "' 'sha256-" +
    sha256Base64(core) +
    "' 'sha256-" +
    sha256Base64(dashboard) +
    "'; style-src 'sha256-" +
    sha256Base64(style) +
    "'; connect-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
  const html =
    '<!doctype html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n' +
    '<meta name="viewport" content="width=device-width, initial-scale=1">\n' +
    '<meta name="color-scheme" content="light dark">\n' +
    '<meta name="robots" content="noindex">\n' +
    "<title>Watchdog</title>\n" +
    '<link rel="icon" href="/favicon.svg" type="image/svg+xml">\n' +
    '<link rel="icon" href="/favicon.ico" sizes="any">\n' +
    '<link rel="apple-touch-icon" href="/apple-touch-icon.png">\n' +
    "<script>" +
    THEME_BOOT +
    "</script>\n<style>" +
    style +
    '</style>\n</head>\n<body data-view="operator">\n' +
    '<noscript><p class="notice warn">This page needs JavaScript.</p></noscript>\n' +
    '<div id="app"></div>\n<script>' +
    core +
    "</script>\n<script>" +
    dashboard +
    "</script>\n</body>\n</html>\n";
  return { html, policy };
}

const FILES = {
  "/assets/v1/geist.woff2": ["v1/geist.woff2", "font/woff2"],
  "/assets/v1/geist-mono.woff2": ["v1/geist-mono.woff2", "font/woff2"],
  "/assets/v1/lockup-dark.svg": ["v1/lockup-dark.svg", "image/svg+xml"],
  "/assets/v1/lockup-light.svg": ["v1/lockup-light.svg", "image/svg+xml"],
  "/assets/v1/compact-dark.svg": ["v1/compact-dark.svg", "image/svg+xml"],
  "/assets/v1/compact-light.svg": ["v1/compact-light.svg", "image/svg+xml"],
  "/assets/v1/mark-dark.svg": ["v1/mark-dark.svg", "image/svg+xml"],
  "/assets/v1/mark-light.svg": ["v1/mark-light.svg", "image/svg+xml"],
  "/favicon.svg": ["favicon/favicon.svg", "image/svg+xml"],
  "/favicon-dark.svg": ["favicon/favicon-dark.svg", "image/svg+xml"],
  "/favicon-light.svg": ["favicon/favicon-light.svg", "image/svg+xml"],
  "/favicon.ico": ["favicon/favicon.ico", "image/x-icon"],
  "/favicon-dark.ico": ["favicon/favicon-dark.ico", "image/x-icon"],
  "/favicon-light.ico": ["favicon/favicon-light.ico", "image/x-icon"],
  "/apple-touch-icon.png": ["favicon/apple-touch-icon.png", "image/png"],
};

function authorized(request) {
  const header = request.headers.authorization || "";
  return header === "Bearer " + FIXTURE_TOKEN;
}

function json(response, status, body) {
  const payload = JSON.stringify(body);
  response.writeHead(status, {
    "content-type": "application/json",
    "cache-control": "no-store",
  });
  response.end(payload);
}

/* A rule is "*" or the start of a path with its query, so one of two reads of
   the same route can fail: "/v1/incidents?status=open". */
function matches(rule, target) {
  if (rule === "*") return true;
  if (rule.endsWith("$")) return target === rule.slice(0, -1);
  return target.startsWith(rule);
}

function normalize(options) {
  const given = options || {};
  const fail = given.fail ? (Array.isArray(given.fail) ? given.fail : [given.fail]) : [];
  const delay = given.delay || 0;
  return {
    refuse: given.refuse || {},
    fail,
    malform: given.malform || {},
    delays: typeof delay === "number" ? (delay > 0 ? { "*": delay } : {}) : delay,
  };
}

export function startFixtureServer(options) {
  const port = (options && options.port) || 0;
  const uiDir = options && options.uiDir;
  const started = fixture((options && options.fixture) || "healthy");
  const state = {
    name: (options && options.fixture) || "healthy",
    ...normalize(options),
    outbox: cloneOutbox(started),
    catalogRevision: started.catalog.revision,
    catalogLayer: started.catalog.layer,
    catalogRevisions: (started.catalog.revisions || []).slice(),
  };
  const requests = [];
  const server = createServer(async (request, response) => {
    const url = new URL(request.url || "/", "http://127.0.0.1");
    if (url.pathname === "/dashboard" || url.pathname === "/") {
      const page = pageHtml(uiDir);
      response.writeHead(200, {
        "content-type": "text/html; charset=utf-8",
        "content-security-policy": page.policy,
        "x-content-type-options": "nosniff",
        "referrer-policy": "no-referrer",
        "cache-control": "no-cache",
      });
      response.end(page.html);
      return;
    }
    if (FILES[url.pathname]) {
      const [file, type] = FILES[url.pathname];
      response.writeHead(200, { "content-type": type, "cache-control": "no-cache" });
      response.end(readFileSync(join(assets, file)));
      return;
    }
    if (url.pathname.startsWith("/assets/console/")) {
      const compiled = consoleManifest(uiDir);
      const name = consoleAssetName(url.pathname);
      const file = compiled && name ? join(compiled.dir, name) : "";
      if (
        !compiled ||
        !name ||
        !existsSync(file) ||
        name === "source.sha256" ||
        name.startsWith(".")
      ) {
        json(response, 404, { error: "not_found" });
        return;
      }
      response.writeHead(200, {
        "content-type": consoleContentType(name),
        "cache-control": "public, max-age=31536000, immutable",
      });
      response.end(readFileSync(file));
      return;
    }
    /* Playwright switches fixtures through this loopback-only control route.
       Existing Chrome suites keep calling setFixture in process. The route is
       off unless the test runner asks for it, and production never serves it. */
    if (process.env.WATCHDOG_FIXTURE_CONTROL === "1" && url.pathname === "/__playwright/fixture") {
      if (request.method === "GET") {
        json(response, 200, { name: state.name, requests: requests.slice() });
        return;
      }
      if (request.method === "POST") {
        const raw = await readBody(request);
        let body;
        try {
          body = raw ? JSON.parse(raw) : {};
        } catch {
          json(response, 400, { error: "invalid_json" });
          return;
        }
        applyFixture(state, body.fixture || state.name, body);
        requests.length = 0;
        json(response, 200, { name: state.name });
        return;
      }
      json(response, 405, { error: "method_not_allowed" });
      return;
    }
    if (!url.pathname.startsWith("/v1/")) {
      json(response, 404, { error: "not_found" });
      return;
    }
    if (!authorized(request)) {
      json(response, 401, { error: "unauthorized" });
      return;
    }
    const target = url.pathname + url.search;
    requests.push(request.method + " " + target);
    if (request.method === "POST") {
      state.body = await readBody(request);
    } else {
      state.body = "";
    }
    const answer = () => {
      if (state.fail.some((rule) => matches(rule, target))) {
        json(response, 503, { error: "unavailable" });
        return;
      }
      const malformed = Object.keys(state.malform).find((key) => matches(key, target));
      if (malformed) {
        json(response, 200, state.malform[malformed]);
        return;
      }
      const refused = Object.keys(state.refuse).find((key) => matches(key, target));
      if (refused) {
        if (
          state.refuse[refused][0] === 409 &&
          state.refuse[refused][1] === "catalog publish conflict" &&
          typeof state.catalogRevision === "number"
        ) {
          state.catalogRevision += 1;
        }
        json(response, state.refuse[refused][0], { error: state.refuse[refused][1] });
        return;
      }
      serveApi(url, request, response, state);
    };
    const rule = Object.keys(state.delays).find((key) => matches(key, target));
    if (rule) setTimeout(answer, state.delays[rule]);
    else answer();
  });
  return new Promise((resolve) => {
    server.listen(port, "127.0.0.1", () => {
      const address = server.address();
      resolve({
        server,
        port: address.port,
        url: "http://127.0.0.1:" + address.port,
        requests,
        /* `options.fail` lists routes that answer 503. `options.refuse` maps a
           route to the status and error code it answers with, as a server
           that declines the route by name does. `options.malform` maps a
           route to an HTTP 200 body that is not valid evidence.
           `options.delay` is a number of milliseconds for every route, or a
           map of route to delay. */
        setFixture(name, options) {
          applyFixture(state, name, options);
        },
      });
    });
  });
}

function applyFixture(state, name, options) {
  const next = fixture(name);
  state.name = name;
  Object.assign(state, normalize(options));
  state.outbox = cloneOutbox(next);
  state.catalogRevision = next.catalog.revision;
  state.catalogLayer = next.catalog.layer;
  state.catalogRevisions = (next.catalog.revisions || []).slice();
  state.body = "";
}

function cloneOutbox(data) {
  return {
    failed: (data.failed || []).map((row) => ({ ...row })),
    dismissed: (data.dismissed || []).map((row) => ({ ...row })),
    deliveries: (data.deliveries || []).map((row) => ({ ...row })),
    failedCounts: {
      active: data.failedCounts ? data.failedCounts.active : 0,
      dismissed: data.failedCounts ? data.failedCounts.dismissed : 0,
    },
  };
}

function recount(outbox) {
  outbox.failedCounts = { active: outbox.failed.length, dismissed: outbox.dismissed.length };
}

function dismissAlert(outbox, id) {
  const index = outbox.failed.findIndex((row) => row.id === id);
  if (index < 0) return false;
  const [row] = outbox.failed.splice(index, 1);
  row.dismissedAt = Date.now();
  outbox.dismissed.unshift(row);
  for (const delivery of outbox.deliveries) {
    if (delivery.id === id) delivery.dismissedAt = row.dismissedAt;
  }
  recount(outbox);
  return true;
}

function restoreAlert(outbox, id) {
  const index = outbox.dismissed.findIndex((row) => row.id === id);
  if (index < 0) return false;
  const [row] = outbox.dismissed.splice(index, 1);
  delete row.dismissedAt;
  outbox.failed.unshift(row);
  for (const delivery of outbox.deliveries) {
    if (delivery.id === id) delete delivery.dismissedAt;
  }
  recount(outbox);
  return true;
}

function retryAlert(outbox, id) {
  const index = outbox.failed.findIndex((item) => item.id === id);
  if (index < 0) return false;
  outbox.failed.splice(index, 1);
  for (const delivery of outbox.deliveries) {
    if (delivery.id === id) delivery.state = "queued";
  }
  recount(outbox);
  return true;
}

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    request.on("data", (chunk) => chunks.push(chunk));
    request.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    request.on("error", reject);
  });
}

function catalogWrite(state, response) {
  let body;
  try {
    body = state.body ? JSON.parse(state.body) : {};
  } catch {
    json(response, 400, { error: "invalid_json" });
    return;
  }
  const expected = body.expectedRevision;
  if (state.catalogRevision !== expected) {
    json(response, 409, { error: "catalog publish conflict" });
    return;
  }
  if (typeof state.catalogRevision === "number") state.catalogRevision += 1;
  else state.catalogRevision = 1;
  state.catalogRevisions = [{ id: state.catalogRevision }].concat(state.catalogRevisions || []);
  json(response, 200, { ok: true, revision: state.catalogRevision });
}

function serveApi(url, request, response, state) {
  const data = fixture(state.name);
  const outbox = state.outbox || cloneOutbox(data);
  if (request.method === "POST") {
    if (url.pathname === "/v1/diagnostics/test-alert") {
      json(response, 202, { alertId: "alt_fixture_test", deliveryState: "relay_accepted" });
      return;
    }
    const action = url.pathname.match(/^\/v1\/outbox\/([^/]+)\/(ack|restore|retry)$/);
    if (action) {
      const id = decodeURIComponent(action[1]);
      const ok =
        action[2] === "ack"
          ? dismissAlert(outbox, id)
          : action[2] === "restore"
            ? restoreAlert(outbox, id)
            : retryAlert(outbox, id);
      const body =
        action[2] === "ack"
          ? { id, acknowledged: true }
          : action[2] === "restore"
            ? { id, dismissed: false }
            : { id, status: "queued", mode: "same_operation" };
      json(response, ok ? 200 : 404, ok ? body : { error: "not_found" });
      return;
    }
    if (url.pathname === "/v1/outbox/failed/dismiss") {
      const cutoff = Date.now() - 7 * 24 * 60 * 60 * 1000;
      let dismissed = 0;
      for (const row of outbox.failed.slice()) {
        if ((row.updatedAt || 0) <= cutoff && dismissAlert(outbox, row.id)) dismissed += 1;
      }
      json(response, 200, { dismissed });
      return;
    }
    if (url.pathname === "/v1/operator/monitors/try") {
      json(response, 200, { status: "healthy" });
      return;
    }
    if (url.pathname.startsWith("/v1/operator/")) {
      catalogWrite(state, response);
      return;
    }
    const incident = url.pathname.match(/^\/v1\/incidents\/([^/]+)\/(ack|silence)$/);
    if (incident) {
      json(response, 200, {
        id: decodeURIComponent(incident[1]),
        monitorId: "sfs-web",
        status: incident[2] === "silence" ? "silenced" : "acked",
      });
      return;
    }
    const maintenanceEnd = url.pathname.match(/^\/v1\/maintenance\/([^/]+)\/end$/);
    if (maintenanceEnd) {
      json(response, 200, { id: decodeURIComponent(maintenanceEnd[1]), status: "ended" });
      return;
    }
    if (/^\/v1\/monitors\/[^/]+\/maintenance$/.test(url.pathname)) {
      json(response, 201, {
        id: "mw_fixture",
        monitorId: decodeURIComponent(url.pathname.split("/")[3] || ""),
        status: "active",
      });
      return;
    }
    json(response, 200, { revision: state.catalogRevision });
    return;
  }
  if (url.pathname === "/v1/monitors") {
    json(response, 200, data.overview);
    return;
  }
  if (url.pathname === "/v1/incidents") {
    const closed = url.searchParams.get("status") === "closed";
    const limit = Number(url.searchParams.get("limit")) || 50;
    const all = closed ? data.closedIncidents : data.openIncidents;
    json(response, 200, {
      incidents: all.slice(0, limit),
      limit,
      truncated: all.length > limit,
    });
    return;
  }
  if (url.pathname === "/v1/outbox/failed") {
    const dismissed = url.searchParams.get("dismissed") === "true";
    json(response, 200, {
      alerts: dismissed ? outbox.dismissed : outbox.failed,
      active: outbox.failedCounts.active,
      dismissed: outbox.failedCounts.dismissed,
    });
    return;
  }
  if (url.pathname === "/v1/outbox/evidence") {
    json(response, 200, { deliveries: outbox.deliveries, limit: 40 });
    return;
  }
  if (url.pathname === "/v1/status/transports") {
    json(response, 200, data.transports);
    return;
  }
  if (url.pathname === "/v1/diagnostics/monitors") {
    json(response, 200, data.diagnostics);
    return;
  }
  if (url.pathname === "/v1/operator/settings") {
    json(response, 200, {
      runtime: "native",
      version: "fixture",
      checks: {
        environment: true,
        page: data.overview.monitoringEnabled,
        effective: data.overview.monitoringEnabled,
      },
      alerts: {
        environment: true,
        page: data.overview.alertsEnabled,
        effective: data.overview.alertsEnabled,
      },
      retention: { failedAlertDays: 30, closedIncidentDays: 90 },
      settings: [
        { name: "WATCHDOG_ENABLED", value: "true", source: "environment" },
        { name: "ALERTS_ENABLED", value: "true", source: "environment" },
        { name: "CHECK_HISTORY", value: "true", source: "default" },
        { name: "SCHEDULER_STALE_SECONDS", value: "180", source: "default" },
        { name: "PUBLIC_STATUS_PAGE", value: "false", source: "default" },
      ],
    });
    return;
  }
  if (url.pathname === "/v1/operator/catalog") {
    json(response, 200, {
      revision: state.catalogRevision,
      document: state.catalogLayer ? JSON.stringify(state.catalogLayer) : null,
    });
    return;
  }
  if (url.pathname === "/v1/operator/revisions") {
    json(response, 200, {
      active: state.catalogRevision,
      revisions: state.catalogRevisions,
    });
    return;
  }
  if (url.pathname === "/v1/operator/credentials") {
    json(response, 200, { credentials: data.catalog.credentials });
    return;
  }
  if (url.pathname === "/v1/operator/onboarding") {
    const project = url.searchParams.get("project") || "";
    json(response, 200, data.onboarding[project] || data.onboarding["*"]);
    return;
  }
  const history = url.pathname.match(/^\/v1\/monitors\/([^/]+)\/(history|uptime)$/);
  if (history) {
    const stored = (data.historyBy && data.historyBy[history[1]]) || data.history;
    if (history[2] === "uptime") {
      json(response, 200, {
        monitorId: history[1],
        recording: true,
        windows: stored.windows,
        days: stored.days,
      });
      return;
    }
    json(response, 200, {
      monitorId: history[1],
      recording: true,
      checks: stored.checks,
      nextBefore: stored.nextBefore || null,
    });
    return;
  }
  json(response, 404, { error: "not_found" });
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const started = await startFixtureServer({
    port: Number(process.env.PORT || 8791),
    fixture: process.env.FIXTURE || "healthy",
    uiDir: process.env.WATCHDOG_UI_DIR || "",
  });
  process.stdout.write("dashboard fixture server on " + started.url + "\n");
}
