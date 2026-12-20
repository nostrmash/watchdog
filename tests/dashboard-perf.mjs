// Measures the embedded operator dashboard against deterministic fixtures:
// transfer size, first render, navigation, refresh, DOM size, layout shift and
// the number of requests a refresh makes.
//
//   CHROME=/path/to/chrome node tests/dashboard-perf.mjs
//   CHROME=... WATCHDOG_UI_DIR=/path/to/older/ui PERF_LABEL=baseline node tests/dashboard-perf.mjs
//
// The timings depend on the machine. Compare two labels measured on the same
// machine in the same session, and read the counts and sizes as exact.

import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { pageHtml, pageSources, startFixtureServer } from "./dashboard-fixture-server.mjs";
import {
  delay,
  launchChrome,
  openPage,
  redact,
  SECTIONS,
  settle,
} from "./support/dashboard-harness.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const uiDir = process.env.WATCHDOG_UI_DIR || "";
const label = process.env.PERF_LABEL || (uiDir ? "baseline" : "current");
const outDir = process.env.PERF_DIR || join(root, "artifacts/perf");
const RUNS = Number(process.env.PERF_RUNS || 5);
const INVENTORIES = [
  "healthy",
  "incident-history",
  "many-monitors",
  "large-inventory",
  "huge-inventory",
];

function median(values) {
  const sorted = values.slice().sort((left, right) => left - right);
  return sorted[Math.floor(sorted.length / 2)];
}

function round(value) {
  return Math.round(value * 10) / 10;
}

function weigh(text) {
  const bytes = Buffer.from(text, "utf8");
  return {
    raw: bytes.length,
    gzip: gzipSync(bytes, { level: 9 }).length,
    brotli: brotliCompressSync(bytes).length,
  };
}

function sizes() {
  const page = pageHtml(uiDir);
  if (page.compiled) {
    const { readdirSync, readFileSync } = requireFs();
    const files = readdirSync(page.compiled.dir).filter((name) =>
      /^console-.*\.(js|css)$/.test(name),
    );
    const css = files
      .filter((name) => name.endsWith(".css"))
      .map((name) => readFileSync(join(page.compiled.dir, name), "utf8"))
      .join("");
    const js = files
      .filter((name) => name.endsWith(".js"))
      .map((name) => readFileSync(join(page.compiled.dir, name), "utf8"))
      .join("");
    return {
      css: weigh(css),
      coreJs: weigh(""),
      dashboardJs: weigh(js),
      cssAndJs: weigh(css + js),
      document: weigh(page.html),
    };
  }
  const { style, core, dashboard } = pageSources(uiDir);
  return {
    css: weigh(style),
    coreJs: weigh(core),
    dashboardJs: weigh(dashboard),
    cssAndJs: weigh(style + core + dashboard),
    document: weigh(page.html),
  };
}

function requireFs() {
  return { readdirSync, readFileSync };
}

/* Runs before the page's own scripts. It notes when the console first shows
   data and adds up every layout shift. */
const PROBE = `(() => {
  const probe = { shell: 0, shift: 0, shifts: 0, started: 0, inflight: 0, last: 0 };
  globalThis.__probe = probe;
  /* A poll does not disable anything, so the requests themselves say when
     it began and when the last answer was drawn. */
  const send = globalThis.fetch;
  globalThis.fetch = (...args) => {
    probe.started += 1;
    probe.inflight += 1;
    return send(...args).finally(() => {
      probe.inflight -= 1;
      probe.last = performance.now();
    });
  };
  try {
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (entry.hadRecentInput) continue;
        probe.shift += entry.value;
        probe.shifts += 1;
      }
    }).observe({ type: "layout-shift", buffered: true });
  } catch {}
  const watch = new MutationObserver(() => {
    probe.last = performance.now();
    if (!probe.shell && document.querySelector(".shell")) probe.shell = performance.now();
  });
  document.addEventListener("DOMContentLoaded", () => {
    watch.observe(document.getElementById("app"), { childList: true, subtree: true });
  });
})();`;

const NEXT_FRAME = "new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)))";

async function measureInventory(launched, fixture, name) {
  fixture.setFixture(name);
  const first = [];
  const settled = [];
  let page;
  for (let run = 0; run < RUNS; run += 1) {
    page = await openPage(launched, fixture.url + "/dashboard#overview", {
      signedIn: true,
      theme: "dark",
      beforeNavigate: (target) =>
        target.send("Page.addScriptToEvaluateOnNewDocument", { source: PROBE }),
    });
    await page.wait(`document.querySelector(".shell") !== null`, 30000);
    await settle(page);
    first.push(await page.eval("__probe.shell"));
    settled.push(await page.eval("performance.now()"));
    if (run < RUNS - 1) await page.send("Page.close").catch(() => {});
  }
  const loadShift = await page.eval("({ score: __probe.shift, count: __probe.shifts })");

  const sections = {};
  for (const section of SECTIONS) {
    const times = [];
    for (let run = 0; run < RUNS; run += 1) {
      await page.eval(`location.hash = "overview"`);
      await page.eval(NEXT_FRAME);
      times.push(
        await page.eval(`(async () => {
          const start = performance.now();
          location.hash = ${JSON.stringify(section === "overview" ? "monitors" : section)};
          await ${NEXT_FRAME};
          return performance.now() - start;
        })()`),
      );
    }
    await page.eval(`location.hash = ${JSON.stringify(section)}`);
    await page.eval(NEXT_FRAME);
    await settle(page);
    sections[section] = {
      navigateMs: round(median(times)),
      domNodes: await page.eval(`document.querySelectorAll("*").length`),
    };
  }
  /* The overview navigation above went to Monitors, the heaviest section. */
  sections.overview.navigateMs = sections.monitors.navigateMs;
  await page.eval(`location.hash = "overview"`);
  await settle(page);
  sections.overview.domNodes = await page.eval(`document.querySelectorAll("*").length`);

  /* One automatic refresh on the overview: what a poll costs. */
  const refreshTimes = [];
  let pollRequests = 0;
  await page.eval("__probe.shift = 0; __probe.shifts = 0");
  for (let run = 0; run < RUNS; run += 1) {
    const before = fixture.requests.length;
    refreshTimes.push(
      await page.eval(`(async () => {
        const start = performance.now();
        const begun = __probe.started;
        document.dispatchEvent(new Event("visibilitychange"));
        const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
        while (__probe.started === begun && performance.now() < start + 500) await pause(1);
        /* Over when nothing is in flight and nothing has started for 50 ms. */
        let seen = __probe.started;
        for (;;) {
          await pause(50);
          if (__probe.inflight === 0 && __probe.started === seen) break;
          seen = __probe.started;
        }
        return __probe.last - start;
      })()`),
    );
    pollRequests = fixture.requests.length - before;
  }
  const refreshShift = await page.eval("({ score: __probe.shift, count: __probe.shifts })");

  /* The operator's own refresh, which also reloads the 90-day totals. */
  const before = fixture.requests.length;
  await page.eval(`document.querySelector('[data-key="refresh"]').click()`);
  await delay(30);
  await settle(page);
  const manualRequests = fixture.requests.length - before;

  /* One keystroke in the monitor search. */
  await page.eval(`location.hash = "monitors"`);
  await settle(page);
  const keystrokes = [];
  for (let run = 0; run < RUNS; run += 1) {
    keystrokes.push(
      await page.eval(`(async () => {
        const input = document.querySelector('input[type="search"]');
        const start = performance.now();
        input.value = ${JSON.stringify("monitor 1".slice(0, 7 + (run % 2)))};
        input.dispatchEvent(new Event("input", { bubbles: true }));
        await ${NEXT_FRAME};
        await ${NEXT_FRAME};
        return performance.now() - start;
      })()`),
    );
  }
  /* Search is measured above. Clear it so the scroll traverses the full inventory. */
  await page.eval(`(() => {
    const input = document.querySelector('input[type="search"]');
    if (!input) return;
    input.value = "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
  })()`);
  await settle(page);
  const monitors = await page.eval(`document.querySelectorAll('[data-key^="toggle:"]').length`);
  const beforeScrollDom = await page.eval(`document.querySelectorAll("*").length`);
  await page.eval(`(async () => {
    const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
    const root = document.scrollingElement || document.documentElement;
    for (let y = 0; y < root.scrollHeight; y += Math.max(240, window.innerHeight - 80)) {
      root.scrollTo(0, y);
      await pause(40);
    }
    root.scrollTo(0, root.scrollHeight);
    await pause(80);
  })()`);
  const afterScrollDom = await page.eval(`document.querySelectorAll("*").length`);
  const afterScrollBars = await page.eval(
    `document.querySelectorAll(".bars-live, .bars, .bars-placeholder").length`,
  );
  await page.send("Page.close").catch(() => {});
  return {
    monitorsRendered: monitors,
    beforeScrollDom,
    afterScrollDom,
    afterScrollBars,
    firstDataRenderMs: round(median(first)),
    settledMs: round(median(settled)),
    loadLayoutShift: { score: Math.round(loadShift.score * 10000) / 10000, count: loadShift.count },
    pollRefreshMs: round(median(refreshTimes)),
    pollRequests,
    manualRefreshRequests: manualRequests,
    refreshLayoutShift: {
      score: Math.round(refreshShift.score * 10000) / 10000,
      count: refreshShift.count,
    },
    searchKeystrokeMs: round(median(keystrokes)),
    sections,
  };
}

async function main() {
  const report = {
    label,
    source: uiDir || "working tree",
    runs: RUNS,
    viewport: "1440x900",
    sizes: sizes(),
    inventories: {},
  };
  const fixture = await startFixtureServer({ fixture: "healthy", uiDir });
  const launched = await launchChrome();
  report.chrome = launched.version;
  try {
    for (const name of INVENTORIES) {
      report.inventories[name] = await measureInventory(launched, fixture, name);
    }
  } finally {
    await launched.close();
    fixture.server.close();
  }
  mkdirSync(outDir, { recursive: true });
  const file = join(outDir, label + ".json");
  writeFileSync(file, JSON.stringify(report, null, 2) + "\n");
  const size = report.sizes;
  process.stdout.write(
    [
      "label " + label + " · " + report.chrome,
      "css+js raw " +
        size.cssAndJs.raw +
        " gzip " +
        size.cssAndJs.gzip +
        " brotli " +
        size.cssAndJs.brotli,
      "document raw " + size.document.raw + " gzip " + size.document.gzip,
    ]
      .concat(
        Object.entries(report.inventories).map(
          ([name, row]) =>
            name +
            ": first data " +
            row.firstDataRenderMs +
            " ms, poll " +
            row.pollRefreshMs +
            " ms / " +
            row.pollRequests +
            " requests, monitors nav " +
            row.sections.monitors.navigateMs +
            " ms, monitors DOM " +
            row.sections.monitors.domNodes +
            ", overview DOM " +
            row.sections.overview.domNodes +
            ", load shift " +
            row.loadLayoutShift.score +
            ", refresh shift " +
            row.refreshLayoutShift.score +
            ", keystroke " +
            row.searchKeystrokeMs +
            " ms",
        ),
      )
      .join("\n") + "\n",
  );
  process.stdout.write("wrote " + file + "\n");
}

main().catch((error) => {
  process.stderr.write(redact(error) + "\n");
  process.exit(1);
});
