// Qualifies the layout and the accessibility of the operator console in
// Chrome against sanitized fixtures: every section at every reference
// viewport, in both themes. The accessibility scan runs axe-core, which is a
// test dependency and is never part of the page the server ships.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { startFixtureServer } from "./dashboard-fixture-server.mjs";
import {
  SECTIONS,
  VIEWPORTS,
  createSuite,
  expect,
  go,
  launchChrome,
  openPage,
  redact,
  settle,
} from "./support/dashboard-harness.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const uiDir = process.env.WATCHDOG_UI_DIR || join(root, "crates/watchdog-engine/src/ui");
const axeSource = readFileSync(join(root, "node_modules/axe-core/axe.min.js"), "utf8");

/* The hash that shows each section with the most content. */
const ROUTES = {
  overview: "overview",
  monitors: "monitors",
  incidents: "incidents",
  security: "security",
  notifications: "notifications",
  system: "system",
  settings: "settings/services",
};
const SETTINGS = ["services", "alerts", "credentials", "installation", "history"];

let launched = null;
let fixture = null;

async function fresh(name, options = {}) {
  fixture.setFixture(name, { fail: options.fail || [] });
  const errors = [];
  const page = await openPage(
    launched,
    fixture.url + "/dashboard#" + (options.hash || "overview"),
    {
      signedIn: true,
      viewport: options.viewport,
      theme: options.theme || "light",
      beforeNavigate: (opened) =>
        opened.on((method, params) => {
          if (method === "Runtime.exceptionThrown") {
            const detail = params.exceptionDetails;
            errors.push((detail.exception && detail.exception.description) || detail.text);
          }
        }),
    },
  );
  page.errors = errors;
  await page.wait(`document.querySelector(".shell") !== null`, 15000);
  await settle(page);
  return page;
}

async function close(page) {
  expect(page.errors.length === 0, "the page threw", page.errors);
  await page.send("Page.close").catch(() => {});
}

/* Nothing may be wider than the window, and nothing may leave its card. */
const OVERFLOW = `(() => {
  const root = document.documentElement;
  const found = [];
  if (root.scrollWidth > root.clientWidth + 1) found.push("page is " + (root.scrollWidth - root.clientWidth) + " px too wide");
  const label = (node) => node.tagName.toLowerCase() + (node.className && node.className.baseVal === undefined ? "." + String(node.className).trim().split(/\\s+/).join(".") : "");
  for (const card of document.querySelectorAll("section.card, .kpis, header.topbar")) {
    const box = card.getBoundingClientRect();
    if (box.width === 0) continue;
    for (const node of card.querySelectorAll("*")) {
      if (node.closest("svg") && node.tagName.toLowerCase() !== "svg") continue;
      const inner = node.getBoundingClientRect();
      if (inner.width === 0 || inner.height === 0) continue;
      const style = getComputedStyle(node);
      if (style.position === "absolute" || style.position === "fixed") continue;
      if (inner.right > box.right + 1 || inner.left < box.left - 1) {
        found.push(label(node) + " leaves " + label(card) + " by " + Math.round(Math.max(inner.right - box.right, box.left - inner.left)) + " px");
        break;
      }
    }
  }
  return found;
})()`;

const suite = createSuite("dashboard layout");

try {
  if (!process.env.CHROME) throw new Error("CHROME is required");
  fixture = await startFixtureServer({
    fixture: "healthy",
    uiDir: process.env.WATCHDOG_UI_DIR || "",
  });
  launched = await launchChrome();

  await suite.scenario("layout-1", "no section overflows at any reference viewport", async () => {
    const problems = [];
    for (const name of ["delivery-matrix", "long-names", "incident-history"]) {
      const page = await fresh(name);
      for (const [width, height] of VIEWPORTS) {
        await page.setViewport(width, height);
        for (const section of SECTIONS) {
          await go(page, ROUTES[section]);
          for (const issue of await page.eval(OVERFLOW)) {
            problems.push(name + " " + section + " " + width + "x" + height + ": " + issue);
          }
        }
      }
      await close(page);
    }
    expect(problems.length === 0, "a section overflowed", problems.slice(0, 12));
  });

  await suite.scenario(
    "layout-2",
    "settings, open rows and forms fit at every viewport",
    async () => {
      const problems = [];
      const page = await fresh("readiness");
      for (const [width, height] of VIEWPORTS) {
        await page.setViewport(width, height);
        for (const part of SETTINGS) {
          await go(page, "settings/" + part);
          if (part === "alerts")
            await page.wait(
              `!document.getElementById("app").textContent.includes("Checking readiness")`,
            );
          for (const issue of await page.eval(OVERFLOW))
            problems.push("settings/" + part + " " + width + ": " + issue);
        }
        await go(page, "settings/services");
        await page.eval(`document.querySelector('[data-key="edit:sfs-web"]').click()`);
        await page.wait(`document.querySelector('[data-key="monitor-form"]') !== null`);
        for (const issue of await page.eval(OVERFLOW))
          problems.push("monitor form " + width + ": " + issue);
        await page.eval(`document.querySelector('[data-key="monitor-cancel"]').click()`);
        await go(page, "settings/alerts");
        await page.eval(`document.querySelector('[data-key="route:nostrmash"]').click()`);
        await page.wait(`document.querySelector('[data-key="route-form"]') !== null`);
        for (const issue of await page.eval(OVERFLOW))
          problems.push("route form " + width + ": " + issue);
        await page.eval(`document.querySelector('[data-key="route-cancel"]').click()`);
      }
      await close(page);

      const detail = await fresh("critical", { hash: "monitors/sfs-web" });
      for (const [width, height] of VIEWPORTS) {
        await detail.setViewport(width, height);
        await detail.wait(`document.querySelector('[data-key="detail:sfs-web"]') !== null`);
        for (const issue of await detail.eval(OVERFLOW))
          problems.push("monitor detail " + width + ": " + issue);
      }
      await go(detail, "notifications");
      await detail.eval(`document.querySelector('[data-key^="delivery-toggle:"]').click()`);
      await settle(detail);
      for (const [width, height] of VIEWPORTS) {
        await detail.setViewport(width, height);
        for (const issue of await detail.eval(OVERFLOW))
          problems.push("delivery detail " + width + ": " + issue);
      }
      await close(detail);
      expect(problems.length === 0, "a view overflowed", problems.slice(0, 12));
    },
  );

  /* 1280 px at 400% zoom is 320 px of width. Content reflows into one column
     and only the two navigation strips scroll sideways. */
  await suite.scenario(
    "layout-7",
    "content reflows at 320 px, which is 1280 px at 400% zoom",
    async () => {
      const problems = [];
      for (const name of ["delivery-matrix", "long-names", "incident-history", "readiness"]) {
        const page = await fresh(name, { viewport: [320, 640] });
        for (const hash of SECTIONS.map((section) => ROUTES[section]).concat(
          SETTINGS.map((part) => "settings/" + part),
        )) {
          await go(page, hash);
          for (const issue of await page.eval(OVERFLOW))
            problems.push(name + " " + hash + ": " + issue);
          const unreachable = await page.eval(`(() => {
          const width = document.documentElement.clientWidth;
          return [...document.querySelectorAll("#app button, #app a, #app input, #app select, #app textarea")]
            .filter((node) => {
              const box = node.getBoundingClientRect();
              if (box.width === 0 || node.closest('nav, .scroll')) return false;
              return box.right > width + 1 || box.left < -1;
            })
            .map((node) => (node.textContent || node.name || node.type).trim().slice(0, 30));
        })()`);
          if (unreachable.length)
            problems.push(
              name + " " + hash + ": off screen: " + unreachable.slice(0, 4).join(", "),
            );
        }
        await go(page, "monitors");
        const strips = await page.eval(`[...document.querySelectorAll("td.uptime")].map((cell) => {
        const box = cell.getBoundingClientRect();
        const bars = cell.querySelector(".bars");
        if (!bars || box.width === 0) return null;
        const graphic = bars.getBoundingClientRect();
        const marks = [...bars.querySelectorAll(".bar")];
        return {
          inside: graphic.left >= box.left - 0.5 && graphic.right <= box.right + 0.5,
          visible: marks.filter((mark) => mark.getBoundingClientRect().width >= 0.4).length,
        };
      }).filter(Boolean)`);
        for (const strip of strips) {
          if (!strip.inside || strip.visible !== 90)
            problems.push(name + " monitors: strip " + JSON.stringify(strip));
        }
        await close(page);
      }
      expect(problems.length === 0, "a view did not reflow", problems.slice(0, 12));
    },
  );

  await suite.scenario(
    "layout-3",
    "full rows keep their columns whatever generic button rules say",
    async () => {
      const css = readFileSync(join(uiDir, "app.css"), "utf8");
      expect(!css.includes("!important"), "the stylesheet uses no !important");
      expect(!/button\.link\b/.test(css), "no generic button.link rule remains");
      const page = await fresh("attention-matrix");
      const rows = await page.eval(`(() => {
      const measure = (selector) => [...document.querySelectorAll(selector)].map((node) => {
        const style = getComputedStyle(node);
        const parent = node.parentElement.getBoundingClientRect();
        const box = node.getBoundingClientRect();
        const cells = [...node.children].filter((child) => child.getBoundingClientRect().width > 0);
        const lefts = cells.map((child) => Math.round(child.getBoundingClientRect().left));
        return {
          selector,
          display: style.display,
          columns: style.gridTemplateColumns.split(" ").length,
          full: Math.abs(box.width - parent.width) <= 1,
          ordered: lefts.every((left, index) => index === 0 || left >= lefts[index - 1]) && new Set(lefts).size >= 3,
          underline: style.textDecorationLine,
          align: style.textAlign,
        };
      });
      return [".attention-row", ".posture-row", ".estate-row"].flatMap(measure);
    })()`);
      expect(rows.length >= 12, "the rows are on the page", rows.length);
      for (const item of rows) {
        expect(item.display === "grid" && item.columns >= 3, "the row is a grid of columns", item);
        expect(
          item.full && item.ordered,
          "the row spans its list and its cells sit side by side",
          item,
        );
        expect(
          item.underline === "none" && item.align !== "center",
          "the row is not styled as an inline link",
          item,
        );
      }
      /* Project groups hold the same columns, so a header lines up with its rows. */
      const aligned = await page.eval(`(() => {
      const first = document.querySelector(".estate-row");
      const columns = getComputedStyle(first).gridTemplateColumns;
      return [...document.querySelectorAll(".estate-row")].every((node) => getComputedStyle(node).gridTemplateColumns === columns) ||
        [...document.querySelectorAll(".estate-row")].map((node) => getComputedStyle(node).gridTemplateColumns);
    })()`);
      expect(
        aligned === true || new Set(aligned).size <= 2,
        "estate rows share their columns",
        aligned,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "layout-4",
    "the 90-day strip is 180 px inside its 196 px cell",
    async () => {
      const page = await fresh("partial-history", { hash: "monitors" });
      for (const [width, height] of VIEWPORTS) {
        await page.setViewport(width, height);
        await page.wait(
          `document.querySelector("td.uptime .bars") !== null || document.querySelector("td.uptime") === null`,
        );
        const strips = await page.eval(`[...document.querySelectorAll("td.uptime")].map((cell) => {
        const box = cell.getBoundingClientRect();
        const bars = cell.querySelector(".bars");
        if (!bars || box.width === 0) return null;
        const graphic = bars.getBoundingClientRect();
        const marks = [...bars.querySelectorAll(".bar")];
        return {
          cell: Math.round(box.width),
          strip: Math.round(graphic.width),
          inside: graphic.left >= box.left - 0.5 && graphic.right <= box.right + 0.5,
          bars: marks.length,
          visible: marks.filter((mark) => mark.getBoundingClientRect().width >= 0.4).length,
          clipped: cell.scrollWidth > cell.clientWidth + 1,
        };
      }).filter(Boolean)`);
        if (width >= 1280)
          expect(strips.length > 0, "the strip is shown at " + width, strips.length);
        for (const strip of strips) {
          expect(
            strip.bars === 90 && strip.visible === 90,
            "all ninety days are drawn at " + width,
            strip,
          );
          expect(
            strip.inside && !strip.clipped,
            "the strip stays inside its cell at " + width,
            strip,
          );
          if (width >= 1024)
            expect(
              strip.strip === 180 && strip.cell >= 196,
              "the strip is 180 px in a cell of at least 196 px at " + width,
              strip,
            );
        }
        const clipped = await page.eval(
          `[...document.querySelectorAll('tr[data-key^="row:"] td.num')].filter((cell) => cell.scrollWidth > cell.clientWidth + 1).length`,
        );
        expect(clipped === 0, "no figure is clipped at " + width, clipped);
      }
      const text = await page.text();
      expect(/12\/90 d recorded/.test(text), "partial history is labelled");
      await close(page);
    },
  );

  await suite.scenario(
    "layout-5",
    "notification outcome, evidence and actions are visible on a desktop",
    async () => {
      const page = await fresh("delivery-matrix", { hash: "notifications" });
      for (const [width, height] of VIEWPORTS.filter(([size]) => size >= 1280)) {
        await page.setViewport(width, height);
        const table = await page.eval(`(() => {
        const card = [...document.querySelectorAll("section.card")].find((node) => node.querySelector("h2").textContent === "Delivery evidence");
        const box = card.getBoundingClientRect();
        const heads = [...card.querySelectorAll("thead th")].map((node) => ({
          text: node.textContent.trim(),
          inside: node.getBoundingClientRect().right <= Math.min(box.right, innerWidth) + 1 && node.getBoundingClientRect().width > 0,
        }));
        const cells = [...card.querySelectorAll('tr[data-key^="delivery:"]')].map((rowNode) => {
          const parts = [...rowNode.querySelectorAll(".status, button")];
          return parts.every((part) => {
            const inner = part.getBoundingClientRect();
            return inner.width > 0 && inner.right <= Math.min(box.right, innerWidth) + 1 && inner.left >= box.left - 1;
          });
        });
        const scroller = card.querySelector("table").parentElement;
        return { heads, cells, scrolls: scroller.scrollWidth > scroller.clientWidth + 1, cardRight: Math.round(box.right), window: innerWidth };
      })()`);
        for (const name of ["Alert", "Transport", "Outcome", "Relay evidence"]) {
          const head = table.heads.find((item) => item.text === name);
          expect(head && head.inside, name + " is a visible column at " + width, table.heads);
        }
        expect(
          table.cells.length === 9 && table.cells.every(Boolean),
          "every outcome and action is inside the card at " + width,
          table,
        );
        expect(
          !table.scrolls && table.cardRight <= table.window,
          "the table needs no sideways scroll at " + width,
          table,
        );
      }
      await close(page);
    },
  );

  await suite.scenario("layout-6", "both themes and the system preference apply", async () => {
    const page = await fresh("critical", { theme: "dark" });
    const colours = () =>
      page.eval(`({
        theme: document.documentElement.getAttribute("data-theme"),
        page: getComputedStyle(document.body).backgroundColor,
        text: getComputedStyle(document.body).color,
        logo: [...document.querySelectorAll(".sidebar .brand img")].find((node) => node.getBoundingClientRect().width > 0).getAttribute("src"),
        font: getComputedStyle(document.body).fontFamily,
        loaded: document.fonts.check("14px Geist"),
      })`);
    const dark = await colours();
    expect(
      dark.theme === "dark" && dark.page === "rgb(25, 25, 24)",
      "dark uses the brand background",
      dark,
    );
    expect(
      /dark/.test(dark.logo) && dark.logo.startsWith("/assets/v1/"),
      "dark uses the official dark mark",
      dark,
    );
    expect(dark.font.includes("Geist") && dark.loaded, "Geist is the typeface", dark);
    await page.eval(`document.querySelector('[data-key="theme:light"]').click()`);
    await settle(page);
    const light = await colours();
    expect(
      light.theme === "light" && light.page === "rgb(232, 231, 226)",
      "light uses the brand background",
      light,
    );
    expect(/light/.test(light.logo), "light uses the official light mark", light);
    await page.eval(`document.querySelector('[data-key="theme:system"]').click()`);
    await page.send("Emulation.setEmulatedMedia", {
      features: [{ name: "prefers-color-scheme", value: "dark" }],
    });
    await settle(page);
    const system = await colours();
    expect(system.page === "rgb(25, 25, 24)", "system follows the device", system);
    await close(page);
  });

  /* ------------------------------------------------------------------ */
  /* Accessibility                                                       */
  /* ------------------------------------------------------------------ */

  await suite.scenario("a11y-1", "structure, names and keyboard order", async () => {
    const page = await fresh("delivery-matrix");
    for (const section of SECTIONS.concat(SETTINGS.map((part) => "settings/" + part))) {
      await go(page, ROUTES[section] || section);
      const found = await page.eval(`(() => {
        const issues = [];
        const name = (node) =>
          (node.getAttribute("aria-label") || "").trim() ||
          (node.getAttribute("aria-labelledby") ? (document.getElementById(node.getAttribute("aria-labelledby")) || { textContent: "" }).textContent.trim() : "") ||
          node.textContent.trim() || (node.getAttribute("title") || "").trim();
        if (document.querySelectorAll("h1").length !== 1) issues.push("h1 count " + document.querySelectorAll("h1").length);
        if (document.querySelectorAll("main").length !== 1) issues.push("main count");
        for (const node of document.querySelectorAll("button, a[href]")) if (!name(node)) issues.push("unnamed " + node.outerHTML.slice(0, 90));
        for (const node of document.querySelectorAll("input:not([type=hidden]), select, textarea")) {
          const labelled = node.getAttribute("aria-label") || node.getAttribute("aria-labelledby") || node.closest("label") || (node.id && document.querySelector('label[for="' + node.id + '"]'));
          if (!labelled) issues.push("unlabelled " + node.outerHTML.slice(0, 90));
        }
        for (const node of document.querySelectorAll("img")) if (!node.hasAttribute("alt")) issues.push("img without alt");
        for (const node of document.querySelectorAll("svg")) {
          if (!node.getAttribute("aria-hidden") && !node.getAttribute("role") && !node.closest("[aria-hidden]")) issues.push("svg neither hidden nor named: " + (node.getAttribute("class") || ""));
        }
        const levels = [...document.querySelectorAll("h1, h2, h3, h4")].map((node) => Number(node.tagName.slice(1)));
        levels.forEach((level, index) => { if (index && level > levels[index - 1] + 1) issues.push("heading level skips to h" + level); });
        const current = [...document.querySelectorAll('nav[aria-label="Sections"] a[aria-current="page"]')].filter((node) => node.getBoundingClientRect().width > 0);
        const mobileCurrent = document.querySelector('[data-key="mobile-nav"]');
        const mobileVisible = mobileCurrent && mobileCurrent.getBoundingClientRect().width > 0;
        if (current.length !== 1 && !mobileVisible) issues.push("current section links: " + current.length);
        const ids = [...document.querySelectorAll("[id]")].map((node) => node.id);
        if (new Set(ids).size !== ids.length) issues.push("duplicate ids");
        return issues;
      })()`);
      expect(found.length === 0, "structure problems in " + section, found.slice(0, 8));
    }
    await go(page, "overview");
    const first = await page.eval(`(() => {
      const focusable = [...document.querySelectorAll("a[href], button:not([disabled]), input, select, textarea, [tabindex]")].filter((node) => node.tabIndex >= 0);
      const skip = focusable[0];
      skip.focus();
      const target = document.querySelector(skip.getAttribute("href"));
      return { text: skip.textContent, target: target ? target.tagName : "", visible: skip.getBoundingClientRect().top >= 0 };
    })()`);
    expect(
      first.text === "Skip to content" && first.target === "MAIN" && first.visible,
      "the first stop skips to the content",
      first,
    );
    /* Every control shows a focus ring that is not the default hidden one. */
    const rings = await page.eval(`(() => {
      const css = [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules]).map((rule) => rule.cssText || "").join("\\n");
      return { focusVisible: /:focus-visible/.test(css), removed: /outline:\\s*(none|0)\\b/.test(css.replace(/:focus:not\\(:focus-visible\\)[^}]*}/g, "")) };
    })()`);
    expect(rings.focusVisible, "focus-visible rings are defined", rings);
    await close(page);
  });

  await suite.scenario(
    "a11y-2",
    "axe-core finds no violation in any section or theme",
    async () => {
      const problems = [];
      const scanned = { views: 0, rules: 0, contrast: 0, unsure: 0 };
      /* An open dialog makes the rest of the page inert, so less is examined. */
      const scan = async (page, where, least = { rules: 20, contrast: 10 }) => {
        await page.eval(axeSource + "; undefined");
        const result = await page.eval(`axe.run(document, {
        runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"] },
      }).then((outcome) => ({
        passed: outcome.passes.map((item) => item.id),
        contrastChecked: (outcome.passes.find((item) => item.id === "color-contrast") || { nodes: [] }).nodes.length,
        contrastUnsure: (outcome.incomplete.find((item) => item.id === "color-contrast") || { nodes: [] }).nodes.length,
        violations: outcome.violations.map((item) => ({
          id: item.id,
          impact: item.impact,
          nodes: item.nodes.length,
          first: item.nodes[0].target.join(" "),
          why: (item.nodes[0].failureSummary || "").split("\\n").slice(1, 2).join(" ").trim(),
        })),
      }))`);
        /* A scan that checked nothing would also report nothing. */
        expect(
          result.passed.length >= least.rules && result.contrastChecked >= least.contrast,
          "axe examined the page at " + where,
          {
            rules: result.passed.length,
            contrast: result.contrastChecked,
          },
        );
        scanned.rules = Math.max(scanned.rules, result.passed.length);
        scanned.contrast += result.contrastChecked;
        scanned.unsure += result.contrastUnsure;
        scanned.views += 1;
        for (const item of result.violations)
          problems.push(
            where +
              ": " +
              item.id +
              " (" +
              item.impact +
              ", " +
              item.nodes +
              ") " +
              item.first +
              " " +
              item.why,
          );
      };
      for (const theme of ["light", "dark"]) {
        for (const [name, viewport] of [
          ["delivery-matrix", [1440, 900]],
          ["attention-matrix", [390, 844]],
        ]) {
          const page = await fresh(name, { theme, viewport });
          for (const section of SECTIONS) {
            await go(page, ROUTES[section]);
            await scan(page, theme + " " + viewport[0] + " " + section);
          }
          if (viewport[0] > 1000) {
            for (const part of SETTINGS.slice(1)) {
              await go(page, "settings/" + part);
              await scan(page, theme + " settings/" + part);
            }
            await go(page, "monitors/sfs-web");
            await page.wait(`document.querySelector('[data-key="detail:sfs-web"]') !== null`);
            await scan(page, theme + " monitor detail");
            await go(page, "settings/services");
            await page.eval(`document.querySelector('[data-key="edit:sfs-web"]').click()`);
            await page.wait(`document.querySelector('[data-key="monitor-form"]') !== null`);
            await scan(page, theme + " monitor form");
            await page.eval(`document.querySelector('[data-key="remove:sfs-web"]').click()`);
            await page.wait(`document.getElementById("confirm-dialog") !== null`);
            await scan(page, theme + " confirm dialog", { rules: 12, contrast: 3 });
          }
          await close(page);
        }
      }
      const unique = [...new Set(problems)];
      process.stdout.write(
        "     axe-core: " +
          scanned.views +
          " views, up to " +
          scanned.rules +
          " rules passed per view, " +
          scanned.contrast +
          " text contrasts passed, " +
          scanned.unsure +
          " left for a person to judge\n",
      );
      expect(unique.length === 0, unique.length + " axe violations", unique.slice(0, 25));
    },
  );
} catch (error) {
  process.stdout.write(redact(error) + "\n");
  process.exitCode = 1;
} finally {
  suite.finish();
  if (launched) await launched.close();
  if (fixture) fixture.server.close();
}
