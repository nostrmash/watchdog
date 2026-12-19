// Serves the embedded dashboard against deterministic fixtures. It never
// prints the fixture token and it does not talk to production.

import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FIXTURE_TOKEN, fixture } from "./fixtures/dashboard/states.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const ui = join(root, "crates/watchdog-engine/src/ui");
const assets = join(root, "crates/watchdog-engine/ui-assets");
const STYLE = readFileSync(join(ui, "app.css"), "utf8");
const LOGIC = readFileSync(join(ui, "logic.js"), "utf8");
const CORE_UI = readFileSync(join(ui, "core.js"), "utf8");
const DASHBOARD = readFileSync(join(ui, "dashboard.js"), "utf8");
const CORE = LOGIC + "\n" + CORE_UI;
const THEME_BOOT =
  '(function(){try{var p=localStorage.getItem("watchdog.theme");if(p!=="light"&&p!=="dark")p="system";document.documentElement.setAttribute("data-theme",p);document.documentElement.style.colorScheme=p==="system"?"light dark":p;}catch(e){}})();';

function sha256Base64(text) {
  return createHash("sha256").update(text).digest("base64");
}

function pageHtml() {
  const policy =
    "default-src 'none'; script-src 'sha256-" +
    sha256Base64(THEME_BOOT) +
    "' 'sha256-" +
    sha256Base64(CORE) +
    "' 'sha256-" +
    sha256Base64(DASHBOARD) +
    "'; style-src 'sha256-" +
    sha256Base64(STYLE) +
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
    STYLE +
    '</style>\n</head>\n<body data-view="operator">\n' +
    '<noscript><p class="notice warn">This page needs JavaScript.</p></noscript>\n' +
    '<div id="app"></div>\n<script>' +
    CORE +
    "</script>\n<script>" +
    DASHBOARD +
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

export function startFixtureServer(options) {
  const port = (options && options.port) || 0;
  const state = { name: (options && options.fixture) || "healthy", fail: "", delay: 0 };
  const server = createServer((request, response) => {
    const url = new URL(request.url || "/", "http://127.0.0.1");
    if (url.pathname === "/dashboard" || url.pathname === "/") {
      const page = pageHtml();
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
    if (url.pathname === "/__fixture" && request.method === "POST") {
      let body = "";
      request.on("data", (chunk) => {
        body += chunk;
      });
      request.on("end", () => {
        const next = JSON.parse(body || "{}");
        if (next.fixture) state.name = next.fixture;
        state.fail = next.fail || "";
        state.delay = Number(next.delay) || 0;
        json(response, 200, { ok: true, fixture: state.name });
      });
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
    const send = () => {
      if (state.fail && (state.fail === "*" || url.pathname === state.fail)) {
        json(response, 503, { error: "unavailable" });
        return true;
      }
      return false;
    };
    if (state.delay > 0) {
      setTimeout(() => {
        if (send()) return;
        serveApi(url, response, state);
      }, state.delay);
      return;
    }
    if (send()) return;
    serveApi(url, response, state);
  });
  return new Promise((resolve) => {
    server.listen(port, "127.0.0.1", () => {
      const address = server.address();
      resolve({
        server,
        port: address.port,
        url: "http://127.0.0.1:" + address.port,
        setFixture(name, fail, delay) {
          state.name = name;
          state.fail = fail || "";
          state.delay = Number(delay) || 0;
        },
      });
    });
  });
}

function serveApi(url, response, state) {
  const data = fixture(state.name);
  if (url.pathname === "/v1/monitors") {
    json(response, 200, data.overview);
    return;
  }
  if (url.pathname === "/v1/incidents") {
    const status = url.searchParams.get("status");
    json(response, 200, {
      incidents: status === "closed" ? data.closedIncidents : data.openIncidents,
    });
    return;
  }
  if (url.pathname === "/v1/outbox/failed") {
    const dismissed = url.searchParams.get("dismissed") === "true";
    json(response, 200, {
      alerts: dismissed ? data.dismissed : data.failed,
      active: data.failedCounts.active,
      dismissed: data.failedCounts.dismissed,
    });
    return;
  }
  if (url.pathname === "/v1/outbox/evidence") {
    json(response, 200, { deliveries: data.deliveries });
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
      checks: { effective: true, environment: true },
      alerts: { effective: data.overview.alertsEnabled, environment: true },
      retention: { failedAlertDays: 30, closedIncidentDays: 90 },
      settings: [{ name: "WATCHDOG_ENABLED", value: "true", source: "environment" }],
    });
    return;
  }
  if (url.pathname === "/v1/operator/catalog") {
    json(response, 200, {
      revision: 4,
      document: JSON.stringify({ projects: [], monitors: [], paused: [], routes: {} }),
    });
    return;
  }
  if (url.pathname === "/v1/operator/revisions") {
    json(response, 200, { revisions: [] });
    return;
  }
  if (url.pathname === "/v1/operator/credentials") {
    json(response, 200, { credentials: [] });
    return;
  }
  if (url.pathname.startsWith("/v1/operator/onboarding")) {
    json(response, 200, { join: "joined", recipientTokenReady: true });
    return;
  }
  const history = url.pathname.match(/^\/v1\/monitors\/([^/]+)\/(history|uptime)$/);
  if (history) {
    if (history[2] === "uptime") {
      json(response, 200, { windows: data.history.windows, days: data.history.days });
      return;
    }
    json(response, 200, { checks: data.history.checks, nextBefore: null });
    return;
  }
  json(response, 404, { error: "not_found" });
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const started = await startFixtureServer({
    port: Number(process.env.PORT || 8791),
    fixture: process.env.FIXTURE || "healthy",
  });
  process.stdout.write("dashboard fixture server on " + started.url + "\n");
}
