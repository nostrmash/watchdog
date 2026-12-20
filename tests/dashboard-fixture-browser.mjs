// Qualifies what the operator console shows, in Chrome, against sanitized
// fixtures. Every scenario reads the rendered page: the text, the tone and
// the accessible name of each indicator. It does not print the fixture token
// and it does not talk to production.

import { startFixtureServer } from "./dashboard-fixture-server.mjs";
import { FIXTURE_TOKEN } from "./fixtures/dashboard/states.mjs";
import {
  createSuite,
  delay,
  expect,
  go,
  launchChrome,
  openPage,
  redact,
  refresh,
  settle,
  snapshot,
} from "./support/dashboard-harness.mjs";

const OPEN = "/v1/incidents?status=open";
const CLOSED = "/v1/incidents?status=closed";
const ATTEMPTS = "/v1/outbox/evidence";
const FAILED = "/v1/outbox/failed";
const DISMISSED = "/v1/outbox/failed?dismissed=true";
const ONBOARDING = "/v1/operator/onboarding";

let launched = null;
let fixture = null;

/* A new signed-in page on one fixture. `fail` and `delay` apply from the
   first request, so a scenario can start from a failed or slow first read. */
async function fresh(name, options = {}) {
  fixture.setFixture(name, {
    fail: options.fail || [],
    delay: options.delay || 0,
    malform: options.malform || {},
    refuse: options.refuse || {},
  });
  const errors = [];
  const page = await openPage(
    launched,
    fixture.url + "/dashboard#" + (options.hash || "overview"),
    {
      signedIn: options.signedIn !== false,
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
  if (options.wait !== false) {
    await page.wait(`document.querySelector(".shell, [data-key='refresh']") !== null`, 15000);
    await settle(page);
  }
  return page;
}

/* A signed-in page on whatever the fixture server is set to serve. */
async function openSigned(hash) {
  const errors = [];
  const page = await openPage(launched, fixture.url + "/dashboard#" + hash, {
    signedIn: true,
    theme: "light",
    beforeNavigate: (opened) =>
      opened.on((method, params) => {
        if (method === "Runtime.exceptionThrown") {
          const detail = params.exceptionDetails;
          errors.push((detail.exception && detail.exception.description) || detail.text);
        }
      }),
  });
  page.errors = errors;
  await page.wait(`document.querySelector(".shell") !== null`, 15000);
  await settle(page);
  return page;
}

async function close(page) {
  expect(page.errors.length === 0, "the page threw", page.errors);
  await page.send("Page.close").catch(() => {});
}

/* One table row or list entry by its key: its words, and each status in it. */
function row(page, key) {
  return page.eval(`(() => {
    const node = document.querySelector('[data-key="${key}"]');
    if (!node) return null;
    const words = (item) => item.textContent.replace(/\\s+/g, " ").trim();
    const tone = (item) => ["ok", "warn", "bad", "plain", "info"].find((kind) => item.classList.contains(kind)) || "";
    return {
      text: words(node),
      status: [...node.querySelectorAll(".status, .pill")].map((item) => ({ text: words(item), tone: tone(item) })),
      buttons: [...node.querySelectorAll("button")].map((item) => ({
        key: item.getAttribute("data-key") || "",
        text: words(item),
        disabled: item.disabled,
      })),
    };
  })()`);
}

function click(page, key) {
  return page.eval(`document.querySelector('[data-key="${key}"]').click()`);
}

const has = (text, part) => text.includes(part);

/* Every indicator of open incidents must say the same thing. */
function incidentIndicators(view) {
  return {
    kpi: view.kpis["Open incidents"] || view.kpis.Open,
    posture: view.posture.Incidents,
    nav: view.nav.incidents,
  };
}

const suite = createSuite("dashboard fixtures");

try {
  if (!process.env.CHROME) throw new Error("CHROME is required");
  /* WATCHDOG_UI_DIR points the suite at another copy of the interface, which
     is how a deliberately broken copy is shown to fail it. */
  fixture = await startFixtureServer({
    fixture: "healthy",
    uiDir: process.env.WATCHDOG_UI_DIR || "",
  });
  launched = await launchChrome();

  /* ------------------------------------------------------------------ */
  /* P0 3.1  Incident evidence never contradicts itself                  */
  /* ------------------------------------------------------------------ */

  await suite.scenario(
    "overview-live-1",
    "a failed live refresh cannot stay a current all-clear when historical uptime later succeeds",
    async () => {
      const page = await fresh("healthy");
      let view = await snapshot(page);
      expect(
        view.banners.length === 1 && view.banners[0].tone === "ok",
        "the healthy page starts as an all-clear",
        view.banners,
      );
      await refresh(page, fixture, "healthy", { fail: ["/v1/monitors$"] });
      view = await snapshot(page);
      expect(
        !view.banners.some((banner) => banner.tone === "ok"),
        "a failed live refresh is not a current all-clear",
        view.banners,
      );
      expect(
        has(view.text, "not a current all-clear") || has(view.text, "not current"),
        "the page says the live observation is not current",
        view.text.slice(0, 400),
      );
      expect(
        view.notices.some((notice) => has(notice.text, "latest refresh failed")),
        "the notice names the failed live refresh",
        view.notices,
      );
      await refresh(page, fixture, "healthy");
      view = await snapshot(page);
      expect(
        view.banners.length === 1 && view.banners[0].tone === "ok",
        "recovery restores the all-clear",
        view.banners,
      );
      await close(page);
    },
  );

  await suite.scenario("incident-1", "first read succeeds with zero incidents", async () => {
    const page = await fresh("healthy");
    let view = await snapshot(page);
    const shown = incidentIndicators(view);
    expect(
      shown.kpi.value === "0" && shown.kpi.tone === "ok",
      "the count is a current zero",
      shown.kpi,
    );
    expect(shown.kpi.note === "none open", "the count says none open", shown.kpi);
    expect(
      shown.posture.label === "Clear" && shown.posture.tone === "ok",
      "posture is clear",
      shown.posture,
    );
    expect(shown.nav.badge === "", "the navigation carries no incident badge", shown.nav);
    expect(
      view.banners.length === 1 && view.banners[0].tone === "ok",
      "one all-clear banner",
      view.banners,
    );
    expect(view.notices.length === 0, "no evidence warning", view.notices);
    expect(view.attention.length === 0, "nothing needs attention", view.attention);
    await go(page, "incidents");
    view = await snapshot(page);
    expect(
      view.banners[0].text === "No incident is open.",
      "the incidents page is clear",
      view.banners,
    );
    expect(
      has(view.cards["Open incidents"].text, "No incident is open."),
      "the list says none is open",
    );
    expect(
      view.kpis.Open.value === "0" && view.kpis.Open.tone === "ok",
      "open is a current zero",
      view.kpis.Open,
    );
    await close(page);
  });

  await suite.scenario(
    "incident-2-3-4",
    "a later failed refresh makes zero last known on every view, and recovery clears it",
    async () => {
      const page = await fresh("healthy");
      await refresh(page, fixture, "healthy", { fail: [OPEN] });
      let view = await snapshot(page);
      let shown = incidentIndicators(view);
      expect(
        shown.kpi.value === "0" && shown.kpi.tone === "warn",
        "the zero is marked as not current",
        shown.kpi,
      );
      expect(
        shown.kpi.note.startsWith("Last known"),
        "the count says when it was known",
        shown.kpi,
      );
      expect(
        shown.kpi.name.includes("Last known"),
        "the accessible name says last known",
        shown.kpi,
      );
      expect(
        shown.posture.label === "Last known" && shown.posture.tone === "warn",
        "posture is last known",
        shown.posture,
      );
      expect(
        has(shown.posture.detail, "not a current all-clear"),
        "posture refuses the all-clear",
        shown.posture,
      );
      expect(
        shown.nav.badge === "?" && shown.nav.tone === "warn",
        "the navigation shows an unknown",
        shown.nav,
      );
      expect(has(shown.nav.name, "not current"), "the navigation name says not current", shown.nav);
      expect(
        !view.banners.some((banner) => banner.tone === "ok"),
        "no all-clear banner remains",
        view.banners,
      );
      expect(!has(view.text, "No incident is open."), "nothing states that no incident is open");
      expect(
        view.attention.some(
          (item) => item.key === "incidents-missing" && item.title === "Incident evidence is stale",
        ),
        "the queue names the stale evidence",
        view.attention,
      );
      /* One banner says it. A second warning above it would repeat it. */
      expect(
        view.banners.length === 1 &&
          has(view.banners[0].text, "The latest incident read failed. Last known"),
        "the banner names the source and its age",
        view.banners,
      );
      expect(view.notices.length === 0, "the same fact is not stacked above it", view.notices);

      /* Navigation to Incidents while the evidence is stale. */
      await go(page, "incidents");
      view = await snapshot(page);
      expect(view.banners[0].tone === "warn", "the incidents banner warns", view.banners);
      expect(
        has(view.banners[0].text, "not a current all-clear"),
        "the banner refuses the all-clear",
        view.banners,
      );
      expect(
        has(view.cards["Open incidents"].text, "No incident was open at the last successful read"),
        "the empty list is dated",
        view.cards["Open incidents"].text,
      );
      expect(!has(view.text, "No incident is open."), "the page does not claim a current zero");
      for (const label of ["Open", "Critical", "Unacknowledged", "Silenced"]) {
        expect(
          view.kpis[label].tone === "warn" && view.kpis[label].note.startsWith("Last known"),
          label + " is last known",
          view.kpis[label],
        );
      }
      expect(view.nav.incidents.badge === "?", "the badge agrees on this view", view.nav.incidents);

      /* Recovery. */
      await refresh(page, fixture, "healthy");
      view = await snapshot(page);
      expect(
        view.banners[0].text === "No incident is open.",
        "recovery restores the all-clear",
        view.banners,
      );
      expect(view.notices.length === 0, "the warning is gone", view.notices);
      expect(
        view.kpis.Open.tone === "ok" && view.kpis.Open.note === "incidents",
        "open is current again",
        view.kpis.Open,
      );
      expect(view.nav.incidents.badge === "", "the badge is gone", view.nav.incidents);
      await go(page, "overview");
      view = await snapshot(page);
      shown = incidentIndicators(view);
      expect(
        shown.kpi.tone === "ok" && shown.posture.label === "Clear",
        "overview is current again",
        shown,
      );
      expect(view.attention.length === 0, "the queue is empty again", view.attention);
      await close(page);
    },
  );

  await suite.scenario(
    "incident-malformed",
    "HTTP 200 with a missing incidents collection is not an all-clear",
    async () => {
      const page = await fresh("healthy");
      await refresh(page, fixture, "healthy", {
        malform: { "/v1/incidents?status=open": { truncated: false } },
      });
      const view = await snapshot(page);
      const shown = incidentIndicators(view);
      expect(
        shown.kpi.tone === "warn" && shown.kpi.note.startsWith("Last known"),
        "the last known zero is marked as not current",
        shown.kpi,
      );
      expect(
        !view.banners.some((banner) => banner.tone === "ok"),
        "no all-clear banner remains",
        view.banners,
      );
      expect(!has(view.text, "No incident is open."), "nothing states that no incident is open");
      await close(page);
    },
  );

  await suite.scenario("incident-5", "the first incident read fails", async () => {
    const page = await fresh("healthy", { fail: [OPEN] });
    let view = await snapshot(page);
    const shown = incidentIndicators(view);
    expect(
      shown.kpi.value === "\u2014" && shown.kpi.note === "Unavailable",
      "the count is unknown, not zero",
      shown.kpi,
    );
    expect(shown.kpi.tone === "unknown", "the unknown count is not coloured as healthy", shown.kpi);
    expect(
      shown.posture.label === "Unavailable" && shown.posture.tone === "warn",
      "posture is unavailable",
      shown.posture,
    );
    expect(
      shown.nav.badge === "?" && shown.nav.tone === "warn",
      "the navigation shows an unknown",
      shown.nav,
    );
    expect(
      !view.banners.some((banner) => banner.tone === "ok"),
      "no all-clear banner",
      view.banners,
    );
    expect(
      view.attention.some((item) => item.title === "Incident evidence is unavailable"),
      "the queue names the missing evidence",
      view.attention,
    );
    expect(!has(view.text, "No incident is open."), "nothing states that no incident is open");
    await go(page, "incidents");
    view = await snapshot(page);
    expect(
      has(view.cards["Open incidents"].text, "An empty list is not proof that nothing is open"),
      "the list explains the empty state",
      view.cards["Open incidents"].text,
    );
    expect(view.kpis.Open.value === "\u2014", "open is unknown here too", view.kpis.Open);
    await close(page);
  });

  await suite.scenario(
    "incident-6",
    "previously open incidents stay visible as last known",
    async () => {
      const page = await fresh("critical");
      await refresh(page, fixture, "critical", { fail: [OPEN] });
      let view = await snapshot(page);
      const shown = incidentIndicators(view);
      expect(
        shown.kpi.value === "1" && shown.kpi.tone === "warn",
        "the last known count is kept and marked",
        shown.kpi,
      );
      expect(
        shown.nav.badge === "1?" && shown.nav.tone === "warn",
        "the badge shows the count as uncertain",
        shown.nav,
      );
      expect(
        has(shown.nav.name, "last known 1 open, not current"),
        "the badge name agrees",
        shown.nav,
      );
      expect(
        has(shown.posture.detail, "Last known") && has(shown.posture.detail, "1 open incident"),
        "posture keeps the count",
        shown.posture,
      );
      const item = view.attention.find((entry) => entry.key === "incident:inc-critical-1");
      expect(
        item && has(item.meta, "Last known, not current."),
        "the incident row is marked last known",
        view.attention,
      );
      await go(page, "incidents");
      view = await snapshot(page);
      const entry = await row(page, "incident:inc-critical-1");
      expect(entry !== null, "the incident is still listed");
      expect(
        view.cards["Open incidents"].pills.some((pill) => pill.text.startsWith("Last known")),
        "the list is dated",
        view.cards["Open incidents"].pills,
      );
      expect(
        view.kpis.Open.value === "1" && view.kpis.Open.tone === "warn",
        "open is last known",
        view.kpis.Open,
      );
      await close(page);
    },
  );

  await suite.scenario("incident-7", "open and resolved evidence fail independently", async () => {
    let page = await fresh("critical", { fail: [CLOSED], hash: "incidents" });
    let view = await snapshot(page);
    expect(
      view.banners[0].tone === "bad" && has(view.banners[0].text, "1 open incident"),
      "open incidents are current",
      view.banners,
    );
    expect(
      view.kpis.Open.value === "1" && view.kpis.Open.tone === "bad",
      "open count is current",
      view.kpis.Open,
    );
    expect(
      view.kpis["Resolved, 7 days"].value === "\u2014",
      "resolved count is unknown",
      view.kpis["Resolved, 7 days"],
    );
    expect(
      has(
        view.cards["Resolved incidents"].text,
        "could not be read. This is not an empty history.",
      ),
      "the resolved list explains itself",
      view.cards["Resolved incidents"].text,
    );
    expect(
      view.nav.incidents.badge === "1" && view.nav.incidents.tone === "bad",
      "the badge counts open incidents",
      view.nav.incidents,
    );
    await close(page);

    page = await fresh("incident-history", { fail: [OPEN], hash: "incidents" });
    view = await snapshot(page);
    expect(view.kpis.Open.value === "\u2014", "open count is unknown", view.kpis.Open);
    expect(
      has(view.cards["Open incidents"].text, "could not be read"),
      "the open list is unavailable",
    );
    expect(
      view.kpis["Resolved, 7 days"].value !== "\u2014",
      "resolved count is current",
      view.kpis["Resolved, 7 days"],
    );
    expect(
      has(view.cards["Resolved incidents"].text, "Showing 20 of 100 loaded"),
      "resolved incidents are listed",
      view.cards["Resolved incidents"].text.slice(-200),
    );
    expect(view.nav.incidents.badge === "?", "the badge is unknown", view.nav.incidents);
    await close(page);
  });

  await suite.scenario("incident-8", "a truncated history says what is not loaded", async () => {
    const page = await fresh("incident-history", { hash: "incidents" });
    const view = await snapshot(page);
    const text = view.cards["Resolved incidents"].text;
    expect(has(text, "latest 100"), "the count is named as the latest", text.slice(0, 120));
    expect(
      has(
        text,
        "Only the latest 100 resolved incidents are loaded. Earlier ones exist and are not shown.",
      ),
      "truncation is disclosed",
      text.slice(-220),
    );
    await click(page, "timeline:30d");
    await settle(page);
    const drawn = await page.eval(`(() => {
      const svg = document.querySelector(".timeline svg");
      return {
        unknown: svg.querySelectorAll("rect.unknown").length,
        note: svg.querySelector("rect.unknown title") ? svg.querySelector("rect.unknown title").textContent : "",
      };
    })()`);
    expect(
      drawn.unknown === 1 && has(drawn.note, "are not loaded"),
      "the timeline marks the unloaded range",
      drawn,
    );
    await close(page);
  });

  /* ------------------------------------------------------------------ */
  /* P0 3.2  Delivery posture                                            */
  /* ------------------------------------------------------------------ */

  const deliveryIndicators = (view) => ({
    posture: view.posture["Delivery evidence"],
    nav: view.nav.notifications,
  });

  await suite.scenario(
    "delivery-1",
    "current evidence with nothing wrong is clear everywhere",
    async () => {
      const page = await fresh("healthy");
      let view = await snapshot(page);
      const shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Clear" && shown.posture.tone === "ok",
        "posture is clear",
        shown.posture,
      );
      expect(shown.nav.badge === "", "no badge", shown.nav);
      await go(page, "notifications");
      view = await snapshot(page);
      expect(
        view.kpis["Queued or retrying"].value === "0" &&
          view.kpis["Terminal failures"].value === "0",
        "the counts are zero",
        view.kpis,
      );
      expect(
        view.kpis["Device delivery"].note === "Not observable",
        "device delivery is never claimed",
        view.kpis["Device delivery"],
      );
      expect(
        has(view.text, "Relay acceptance is not phone delivery"),
        "the limit of the evidence is stated",
      );
      expect(
        !/\bdelivered to (the|a) (phone|device)\b/i.test(view.text),
        "no phone delivery is claimed",
      );
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-2",
    "queued, retrying and failed alerts agree in colour, count and name",
    async () => {
      const page = await fresh("delivery-matrix");
      let view = await snapshot(page);
      const shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Failures" && shown.posture.tone === "bad",
        "posture names the failures",
        shown.posture,
      );
      expect(
        shown.posture.detail === "2 alerts queued or retrying \u00b7 3 terminal failures.",
        "posture counts both",
        shown.posture,
      );
      expect(
        shown.nav.badge === "5" && shown.nav.tone === "bad",
        "the badge is their sum",
        shown.nav,
      );
      expect(has(shown.nav.name, "5 delivery problems"), "the badge name agrees", shown.nav);
      const failures = view.attention.filter((item) => item.key.startsWith("failed:"));
      expect(
        failures.length === 3 &&
          failures.every((item) => item.tone === "bad" && item.pill === "Delivery"),
        "each failure is in the queue",
        view.attention,
      );
      await go(page, "notifications");
      view = await snapshot(page);
      expect(
        view.kpis["Queued or retrying"].value === "2" &&
          view.kpis["Queued or retrying"].tone === "warn",
        "queued is a warning",
        view.kpis["Queued or retrying"],
      );
      expect(
        view.kpis["Terminal failures"].value === "3" &&
          view.kpis["Terminal failures"].tone === "bad",
        "failures are failures",
        view.kpis["Terminal failures"],
      );
      expect(
        view.kpis["Accepted by relay"].value === "4" &&
          view.kpis["Accepted by relay"].tone !== "ok",
        "relay acceptance is not shown as success",
        view.kpis["Accepted by relay"],
      );
      const rows =
        await page.eval(`[...document.querySelectorAll('tr[data-key^="delivery:"]')].map((node) => {
      const status = node.querySelector(".status");
      return {
        outcome: status.textContent.trim(),
        tone: ["ok", "warn", "bad", "plain", "info"].find((kind) => status.classList.contains(kind)) || "",
        text: node.textContent.replace(/\\s+/g, " "),
      };
    })`);
      expect(rows.length === 9, "every stored attempt is a row", rows.length);
      for (const item of rows) {
        const want = {
          Queued: "warn",
          Retrying: "warn",
          Failed: "bad",
          "Accepted by relay": "info",
        }[item.outcome];
        expect(want === item.tone, "the row tone matches its outcome", item);
        expect(item.tone !== "ok", "no row claims delivery", item);
      }
      expect(
        rows.some((item) => has(item.text, "Project not recorded")),
        "an alert without a project says so",
      );
      expect(!has(view.text, "relay_accepted"), "raw states are not the primary label");
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-3",
    "the reported failure total outranks the listed rows",
    async () => {
      const page = await fresh("notifications", { hash: "notifications" });
      const view = await snapshot(page);
      expect(
        view.kpis["Terminal failures"].value === "12",
        "the total is the server's",
        view.kpis["Terminal failures"],
      );
      expect(
        view.nav.notifications.badge === "12" && view.nav.notifications.tone === "bad",
        "the badge uses the total",
        view.nav.notifications,
      );
      expect(
        has(view.cards["Delivery evidence"].text, "1 of 12 terminal failures are listed"),
        "the cut is disclosed",
      );
      await close(page);
    },
  );

  await suite.scenario("delivery-4", "each evidence source fails on its own", async () => {
    /* Attempt history fails on the first read. Failure totals are current. */
    let page = await fresh("delivery-matrix", { fail: [ATTEMPTS] });
    let view = await snapshot(page);
    let shown = deliveryIndicators(view);
    expect(
      shown.posture.label === "Failures, partial" && shown.posture.tone === "bad",
      "known failures still show",
      shown.posture,
    );
    expect(
      has(shown.posture.detail, "Attempt history unavailable") &&
        has(shown.posture.detail, "3 terminal failures"),
      "the missing half is named",
      shown.posture,
    );
    expect(
      shown.nav.badge === "3?" && has(shown.nav.name, "not current"),
      "the badge is a lower bound",
      shown.nav,
    );
    await go(page, "notifications");
    view = await snapshot(page);
    expect(
      view.kpis["Queued or retrying"].value === "\u2014",
      "queued is unknown",
      view.kpis["Queued or retrying"],
    );
    expect(
      view.kpis["Accepted by relay"].value === "\u2014",
      "accepted is unknown",
      view.kpis["Accepted by relay"],
    );
    expect(
      view.kpis["Terminal failures"].value === "3",
      "failures are current",
      view.kpis["Terminal failures"],
    );
    await close(page);

    /* Failure totals fail on the first read. Attempt history is current. */
    page = await fresh("delivery-matrix", { fail: [FAILED] });
    view = await snapshot(page);
    shown = deliveryIndicators(view);
    expect(
      shown.posture.tone !== "ok" && has(shown.posture.detail, "failure totals unavailable"),
      "posture names the gap",
      shown.posture,
    );
    expect(
      has(shown.posture.detail, "2 alerts queued or retrying"),
      "the queue is still counted",
      shown.posture,
    );
    expect(shown.nav.badge === "2?", "the badge is a lower bound", shown.nav);
    await go(page, "notifications");
    view = await snapshot(page);
    expect(
      view.kpis["Terminal failures"].value === "\u2014" &&
        view.kpis["Terminal failures"].note === "Unavailable",
      "failures are unknown, not zero",
      view.kpis["Terminal failures"],
    );
    expect(view.kpis.Dismissed.value === "\u2014", "dismissed is unknown", view.kpis.Dismissed);
    expect(
      view.kpis["Queued or retrying"].value === "2",
      "queued is current",
      view.kpis["Queued or retrying"],
    );
    await close(page);

    /* Both fail on the first read. */
    page = await fresh("healthy", { fail: [ATTEMPTS, FAILED] });
    view = await snapshot(page);
    shown = deliveryIndicators(view);
    expect(
      shown.posture.label === "Unavailable" && shown.posture.tone === "warn",
      "posture is unavailable, not clear",
      shown.posture,
    );
    expect(shown.nav.badge === "?" && shown.nav.tone === "warn", "the badge is unknown", shown.nav);
    expect(
      !view.banners.some((banner) => banner.tone === "ok"),
      "no all-clear banner",
      view.banners,
    );
    expect(
      view.attention.some((item) => item.key === "delivery-missing"),
      "the queue names the gap",
      view.attention,
    );
    await close(page);
  });

  await suite.scenario(
    "delivery-5",
    "a clear posture goes stale after a failed refresh and recovers",
    async () => {
      const page = await fresh("healthy");
      await refresh(page, fixture, "healthy", { fail: [ATTEMPTS, FAILED] });
      let view = await snapshot(page);
      let shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Stale" && shown.posture.tone === "warn",
        "posture is stale",
        shown.posture,
      );
      expect(has(shown.posture.detail, "last known"), "posture dates what it knows", shown.posture);
      expect(shown.nav.badge === "?", "the badge is unknown", shown.nav);
      expect(
        !view.banners.some((banner) => banner.tone === "ok"),
        "no all-clear banner",
        view.banners,
      );
      await go(page, "notifications");
      view = await snapshot(page);
      expect(
        view.kpis["Terminal failures"].value === "0" &&
          view.kpis["Terminal failures"].tone === "warn",
        "zero is last known",
        view.kpis["Terminal failures"],
      );
      await refresh(page, fixture, "healthy");
      await go(page, "overview");
      view = await snapshot(page);
      shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Clear" && shown.nav.badge === "",
        "recovery clears it",
        shown,
      );

      /* Dismissed failures are their own source and do not change posture. */
      await refresh(page, fixture, "delivery-matrix", { fail: [DISMISSED] });
      view = await snapshot(page);
      shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Failures" && shown.nav.badge === "5",
        "posture does not depend on dismissed rows",
        shown,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-6",
    "transport history is not current readiness, and a failed read is not none",
    async () => {
      let page = await fresh("critical", { hash: "system" });
      let view = await snapshot(page);
      expect(
        has(view.cards.Transports.text, "Historical relay acceptance is not current readiness"),
        "the card states its limit",
      );
      expect(
        has(view.cards.Transports.text, "device delivery, which cannot be observed"),
        "device delivery is not claimed",
      );
      await close(page);
      page = await fresh("critical", {
        hash: "system",
        fail: ["/v1/status/transports", "/v1/diagnostics/monitors"],
      });
      view = await snapshot(page);
      expect(
        has(
          view.cards.Transports.text,
          "could not be read. This does not mean no transport is configured.",
        ),
        "an unread transport list is not an empty one",
        view.cards.Transports.text,
      );
      expect(
        view.cards.Transports.pills.some((pill) => pill.text === "Unavailable"),
        "the card is marked",
        view.cards.Transports.pills,
      );
      const heartbeats = view.cards.Heartbeats.text;
      expect(
        has(heartbeats, "SmartFlowSocial worker loop") && has(heartbeats, "Evidence unavailable"),
        "a configured heartbeat is listed as unknown",
        heartbeats,
      );
      expect(
        !/no heartbeat monitor/i.test(heartbeats),
        "the card does not say none is configured",
        heartbeats,
      );
      expect(
        has(view.cards["Watchdog diagnostics"].text, "Scheduler"),
        "the rest of the page still renders",
      );
      await close(page);
    },
  );

  /* ------------------------------------------------------------------ */
  /* P0 3.3  Alert readiness is asynchronous                             */
  /* ------------------------------------------------------------------ */

  const channel = (page, project, transport) => row(page, "channel:" + project + ":" + transport);

  await suite.scenario("readiness-1", "each state is named from its own evidence", async () => {
    const page = await fresh("readiness", { hash: "settings/alerts" });
    await page.wait(`!document.getElementById("app").textContent.includes("Checking readiness")`);
    const direct = await channel(page, "smartflowsocial", "nip17");
    expect(
      direct.status[0].text === "Ready" && direct.status[0].tone === "ok",
      "a joined route with a token is ready",
      direct,
    );
    expect(direct.buttons[0].disabled === false, "a ready route can be tested", direct.buttons);
    const telegram = await channel(page, "smartflowsocial", "telegram");
    expect(
      telegram.status[0].text === "Not ready" &&
        has(telegram.text, "cred-sfs-telegram is not stored"),
      "a missing credential is the stated reason",
      telegram,
    );
    const group = await channel(page, "nostrmash", "marmot");
    expect(
      group.status[0].text === "Not ready" && has(group.text, "no push token is ready"),
      "a join without a token is not ready",
      group,
    );
    const email = await channel(page, "nostrmash", "email");
    expect(
      email.status[0].text === "Not ready" && has(email.text, "No email recipient is saved"),
      "email without recipients is not ready",
      email,
    );
    const orders = await channel(page, "orders", "marmot");
    expect(
      orders.status[0].text === "Not configured" && orders.status[0].tone !== "bad",
      "a route never set up is not configured",
      orders,
    );
    const ledger = await channel(page, "ledger", "marmot");
    expect(
      ledger.status[0].text === "Unable to verify" && ledger.status[0].tone === "warn",
      "an unreadable authority is neither joined nor not joined",
      ledger,
    );
    expect(
      has(ledger.text, "This is not treated as joined or as not joined"),
      "the reason says what is unknown",
      ledger,
    );
    /* Optional channels with nothing saved are one quiet line, not failures. */
    for (const project of ["smartflowsocial", "nostrmash", "orders", "ledger"]) {
      const unset = await row(page, "unset:" + project);
      expect(
        unset && unset.status[0].text === "Not configured" && unset.status[0].tone === "plain",
        "unset channels are not failures",
        unset,
      );
      expect(unset.buttons.length === 0, "an unset channel offers no test", unset);
    }
    const view = await snapshot(page);
    expect(view.notices.length === 0, "no warning for unset optional channels", view.notices);
    await close(page);
  });

  await suite.scenario("readiness-2", "a slow answer shows loading, never not ready", async () => {
    const page = await fresh("readiness", {
      hash: "settings/alerts",
      delay: { [ONBOARDING]: 900 },
      wait: false,
    });
    await page.wait(
      `document.querySelector('[data-key="channel:smartflowsocial:nip17"]') !== null`,
    );
    const early = await channel(page, "smartflowsocial", "nip17");
    expect(
      early.status[0].text === "Loading" && early.status[0].tone === "",
      "the route is loading",
      early,
    );
    expect(early.buttons[0].disabled === true, "a test waits for readiness", early.buttons);
    const all = await page.eval(
      `[...document.querySelectorAll('tr[data-key^="channel:"] .status')].map((node) => node.textContent)`,
    );
    expect(!all.includes("Unable to verify"), "loading is not a failure", all);
    /* What the catalog already proves is shown without waiting. */
    const telegram = await channel(page, "smartflowsocial", "telegram");
    expect(
      telegram.status[0].text === "Not ready",
      "a catalog fact does not wait for the slow read",
      telegram,
    );
    expect(
      has((await snapshot(page)).cards["Alert channels"].head, "Checking readiness"),
      "the card says it is checking",
    );
    await page.wait(
      `!document.getElementById("app").textContent.includes("Checking readiness")`,
      15000,
    );
    const late = await channel(page, "smartflowsocial", "nip17");
    expect(
      late.status[0].text === "Ready" && late.buttons[0].disabled === false,
      "the route becomes ready",
      late,
    );
    await close(page);
  });

  await suite.scenario(
    "readiness-3",
    "a failed or partial read is unable to verify, and recovery follows",
    async () => {
      const page = await fresh("readiness", {
        hash: "settings/alerts",
        fail: [ONBOARDING + "?project=nostrmash"],
      });
      await page.wait(`!document.getElementById("app").textContent.includes("Checking readiness")`);
      let failed = await channel(page, "nostrmash", "marmot");
      expect(
        failed.status[0].text === "Unable to verify" && failed.status[0].tone === "warn",
        "the failed project is unverified",
        failed,
      );
      expect(
        has(failed.text, "The readiness request failed"),
        "the reason is the failed request",
        failed,
      );
      expect(!has(failed.text, "no push token"), "no reason is invented", failed);
      let other = await channel(page, "smartflowsocial", "nip17");
      expect(other.status[0].text === "Ready", "another project is unaffected", other);

      await refresh(page, fixture, "readiness");
      await page.wait(`!document.getElementById("app").textContent.includes("Checking readiness")`);
      failed = await channel(page, "nostrmash", "marmot");
      expect(
        failed.status[0].text === "Not ready" && has(failed.text, "no push token"),
        "recovery shows the real state",
        failed,
      );

      /* A route that was ready stays testable while its evidence is stale. */
      await refresh(page, fixture, "readiness", { fail: [ONBOARDING] });
      await page.wait(`!document.getElementById("app").textContent.includes("Checking readiness")`);
      other = await channel(page, "smartflowsocial", "nip17");
      expect(
        other.status[0].text === "Ready, last known" && other.status[0].tone === "warn",
        "ready becomes last known",
        other,
      );
      expect(
        other.buttons[0].disabled === false,
        "a last known ready route can still be tested",
        other.buttons,
      );
      const ledger = await channel(page, "ledger", "marmot");
      expect(
        ledger.status[0].text.startsWith("Unable to verify"),
        "an unverified route stays unverified",
        ledger,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "readiness-4",
    "leaving and returning while loading ends in the right state",
    async () => {
      const page = await fresh("readiness", {
        hash: "settings/alerts",
        delay: { [ONBOARDING]: 700 },
        wait: false,
      });
      await page.wait(
        `document.querySelector('[data-key="channel:smartflowsocial:nip17"]') !== null`,
      );
      await page.eval(`location.hash = "overview"`);
      await page.wait(`document.querySelector('[data-key="kpi:Running"]') !== null`);
      await page.eval(`location.hash = "settings/alerts"`);
      await page.wait(
        `document.querySelector('[data-key="channel:smartflowsocial:nip17"]') !== null`,
      );
      await page.wait(
        `!document.getElementById("app").textContent.includes("Checking readiness")`,
        15000,
      );
      await settle(page);
      const direct = await channel(page, "smartflowsocial", "nip17");
      expect(direct.status[0].text === "Ready", "the route is ready", direct);
      const group = await channel(page, "nostrmash", "marmot");
      expect(group.status[0].text === "Not ready", "the group is not ready", group);
      const asked = fixture.requests.filter((line) =>
        line.includes(ONBOARDING + "?project=smartflowsocial"),
      );
      expect(asked.length >= 1, "readiness was asked for", asked.length);
      await close(page);
    },
  );

  /* ------------------------------------------------------------------ */
  /* P0 3.5  Attention queue identity                                    */
  /* ------------------------------------------------------------------ */

  await suite.scenario(
    "attention-1",
    "one problem is one row, and different problems never merge",
    async () => {
      const page = await fresh("attention-matrix");
      const view = await snapshot(page);
      const keys = view.attention.map((item) => item.key);
      expect(new Set(keys).size === keys.length, "every row has its own identity", keys);
      expect(keys.includes("incident:inc-sfs-api"), "the outage incident is listed", keys);
      expect(!keys.includes("down:sfs-api"), "its down monitor is not listed a second time", keys);
      expect(
        keys.includes("failed:out-sfs-api"),
        "the delivery failure of the same monitor stays",
        keys,
      );
      expect(keys.includes("security:sfs-api"), "the security gap of the same monitor stays", keys);
      expect(keys.includes("degraded:nm-api"), "the same name in another project stays", keys);
      expect(
        keys.includes("stale:nm-worker") && keys.includes("incident:inc-nm-worker"),
        "stopped checks stay beside the incident of the same monitor",
        keys,
      );
      expect(
        keys.includes("incident:inc-nm-web"),
        "an incident on a recovered monitor is listed",
        keys,
      );
      const same = view.attention.filter((item) => item.title === "API");
      expect(
        new Set(same.map((item) => item.meta.split(" \u00b7 ")[0])).size === 2,
        "rows of the same name say their project",
        same,
      );
      const ranks = view.attention.map((item) =>
        [
          "Critical",
          "Down",
          "Delivery",
          "Impaired",
          "Incident",
          "Stale",
          "Degraded",
          "Coverage",
          "Warning",
        ].indexOf(item.pill),
      );
      expect(
        ranks.every((rank, index) => rank >= 0 && (index === 0 || rank >= ranks[index - 1])),
        "rows are in severity order",
        view.attention.map((item) => item.pill),
      );
      expect(
        view.attention[0].pill === "Critical" && view.attention[0].tone === "bad",
        "the critical incident is first",
        view.attention[0],
      );
      await refresh(page, fixture, "attention-matrix");
      const again = (await snapshot(page)).attention.map((item) => item.key);
      expect(
        JSON.stringify(again) === JSON.stringify(keys),
        "the order is the same after a refresh",
        again,
      );
      await close(page);
    },
  );

  /* ------------------------------------------------------------------ */
  /* Incidents timeline, System and boot                                 */
  /* ------------------------------------------------------------------ */

  await suite.scenario("timeline-1", "lanes are the affected monitors, by id", async () => {
    const page = await fresh("incident-history", { hash: "incidents" });
    const lanes = () =>
      page.eval(
        `[...document.querySelectorAll(".timeline svg text.lane-name title")].map((node) => node.textContent)`,
      );
    const affected = await lanes();
    expect(
      affected.length === 4 && new Set(affected).size === 4,
      "one lane per affected monitor",
      affected,
    );
    await click(page, "timeline-all");
    await settle(page);
    const all = await lanes();
    const monitors = await page.eval(
      `fetch("/v1/monitors", { headers: { authorization: "Bearer " + sessionStorage.getItem("watchdog.token") } }).then((answer) => answer.json()).then((data) => data.monitors.length)`,
    );
    expect(
      all.length === monitors && all.length > affected.length,
      "unaffected monitors are added on request",
      { all: all.length, monitors },
    );
    await close(page);

    /* Two monitors named alike in different projects keep separate lanes. */
    const twins = await fresh("attention-matrix", { hash: "incidents" });
    const named = await twins.eval(
      `[...document.querySelectorAll(".timeline svg text.lane-name title")].map((node) => node.textContent)`,
    );
    expect(
      named.length === 3 && new Set(named).size === 3,
      "each incident monitor has its own lane",
      named,
    );
    await close(twins);
  });

  await suite.scenario(
    "system-1",
    "a blocked injected script is counted without weakening the policy",
    async () => {
      const page = await fresh("healthy", { hash: "system" });
      const policy = await page.eval(
        `fetch("/dashboard").then((answer) => answer.headers.get("content-security-policy"))`,
      );
      expect(
        (policy.match(/'sha256-/g) || []).length === 1 &&
          /script-src 'sha256-[^']+' 'self'/.test(policy) &&
          /style-src 'self'/.test(policy) &&
          !/unsafe|https?:|\*/.test(policy),
        "the policy names the theme boot hash and same-origin console files",
        policy.replace(/sha256-[^']+/g, "sha256-…"),
      );
      let view = await snapshot(page);
      expect(
        view.cards["Browser security policy"].pills[0].text === "No violation in this session",
        "a clean session says so",
      );
      /* What an edge network does: an inline bootstrap is added to the page. */
      await page.eval(`(() => {
      const script = document.createElement("script");
      script.textContent = "window.__injected = 'secret-marker-value';";
      document.head.appendChild(script);
      const loader = document.createElement("script");
      loader.src = "/cdn-cgi/challenge-platform/scripts/jsd/main.js?token=secret-marker-value";
      document.head.appendChild(loader);
    })()`);
      await delay(200);
      expect(
        (await page.eval(`typeof window.__injected`)) === "undefined",
        "the injected script did not run",
      );
      await click(page, "refresh");
      await settle(page);
      view = await snapshot(page);
      const card = view.cards["Browser security policy"];
      expect(
        card.pills[0].tone === "warn" && /blocked source/.test(card.pills[0].text),
        "the violation is counted",
        card.pills,
      );
      expect(has(card.text, "script-src-elem"), "the directive is named", card.text);
      expect(has(card.text, "Do not relax the policy"), "the remedy keeps the policy", card.text);
      expect(
        !has(view.text, "secret-marker-value") && !has(view.text, "main.js"),
        "no address or script text is shown",
      );
      const recorded = await page.eval(`JSON.stringify(document.watchdogCsp)`);
      expect(
        !has(recorded, "secret-marker-value") && !has(recorded, "cdn-cgi"),
        "no address or script text is recorded",
        recorded,
      );
      const after = await page.eval(
        `fetch("/dashboard").then((answer) => answer.headers.get("content-security-policy"))`,
      );
      expect(after === policy, "the policy is unchanged");
      await close(page);
    },
  );

  await suite.scenario(
    "boot-1",
    "a failed first read keeps the session and can be retried",
    async () => {
      const page = await fresh("healthy", { fail: ["/v1/monitors"], wait: false });
      await page.wait(
        `document.querySelector('[data-key="refresh"]') !== null && document.querySelector(".shell") === null`,
      );
      const text = await page.text();
      expect(has(text, "Try again"), "the page offers a retry", text.slice(0, 300));
      expect(
        (await page.eval(`sessionStorage.getItem("watchdog.token")`)) === FIXTURE_TOKEN,
        "the session token is kept",
      );
      expect(
        (await page.eval(`document.querySelector('input[name="token"]')`)) === null,
        "the sign-in form is not shown",
      );
      fixture.setFixture("healthy");
      await click(page, "refresh");
      await page.wait(`document.querySelector(".shell") !== null`);
      await settle(page);
      expect(
        (await snapshot(page)).kpis.Running.value === "5",
        "the console loads after the retry",
      );
      await close(page);

      /* A rejected token is different: the session ends. */
      const denied = await fresh("healthy", { signedIn: false, wait: false });
      await denied.wait(`document.querySelector('input[name="token"]') !== null`);
      await denied.eval(`(() => {
      const input = document.querySelector('input[name="token"]');
      input.value = "not-the-token";
      input.dispatchEvent(new Event("input", { bubbles: true }));
      document.querySelector('form button[type="submit"]').click();
    })()`);
      await denied.wait(`document.querySelector('[role="alert"], .notice') !== null`);
      expect(
        (await denied.eval(`sessionStorage.getItem("watchdog.token")`)) === null,
        "a rejected token is not stored",
      );
      expect(
        (await denied.eval(`document.querySelector(".shell")`)) === null,
        "the console is not shown",
      );
      await close(denied);
    },
  );

  await suite.scenario(
    "boot-malformed",
    "a first overview with a missing monitors collection does not open the console",
    async () => {
      const page = await fresh("healthy", {
        malform: {
          "/v1/monitors": {
            generatedAt: 1,
            operator: true,
            monitoringEnabled: true,
            alertsEnabled: true,
            recording: true,
            projects: [],
          },
        },
        wait: false,
      });
      await page.wait(
        `document.querySelector('[data-key="refresh"]') !== null && document.querySelector(".shell") === null`,
      );
      const text = await page.text();
      expect(has(text, "Try again"), "the page offers a retry", text.slice(0, 300));
      expect(!has(text, "Checks on"), "the malformed overview is not shown as healthy", text);
      await close(page);
    },
  );

  /* ------------------------------------------------------------------ */
  /* Refresh stability                                                   */
  /* ------------------------------------------------------------------ */

  await suite.scenario(
    "refresh-1",
    "a refresh keeps search, filters, open rows, focus and scroll",
    async () => {
      const page = await fresh("many-monitors", { hash: "monitors" });
      await page.eval(`(() => {
      const input = document.querySelector('[data-key="monitor-filter"]');
      input.focus();
      input.value = "monitor 1";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    })()`);
      await settle(page);
      await click(page, "toggle:mon-010");
      await page.wait(`document.querySelector('[data-key="detail:mon-010"]') !== null`);
      await page.eval(
        `(() => { document.querySelector('[data-key="monitor-filter"]').focus(); window.scrollTo(0, 240); })()`,
      );
      const before = await page.eval(
        `({ rows: document.querySelectorAll('tr[data-key^="row:"]').length, y: window.scrollY })`,
      );
      await refresh(page, fixture, "many-monitors");
      const after = await page.eval(`({
      search: document.querySelector('[data-key="monitor-filter"]').value,
      focused: document.activeElement === document.querySelector('[data-key="monitor-filter"]'),
      open: document.querySelector('[data-key="detail:mon-010"]') !== null,
      expanded: document.querySelector('[data-key="toggle:mon-010"]').getAttribute("aria-expanded"),
      rows: document.querySelectorAll('tr[data-key^="row:"]').length,
      y: window.scrollY,
      theme: document.documentElement.getAttribute("data-theme"),
    })`);
      expect(
        after.search === "monitor 1" && after.focused,
        "the search text and focus are kept",
        after,
      );
      expect(after.open && after.expanded === "true", "the open row stays open", after);
      expect(
        after.rows === before.rows && after.y === before.y,
        "the list and the scroll position are kept",
        { before, after },
      );
      await close(page);
    },
  );

  await suite.scenario(
    "refresh-2",
    "a refresh keeps an unsaved form and an open dialog",
    async () => {
      const page = await fresh("healthy", { hash: "settings/services" });
      await click(page, "edit:sfs-web");
      await page.wait(`document.querySelector('[data-key="monitor-form"]') !== null`);
      await page.eval(`(() => {
      const input = document.querySelector('[data-key="manage:monitorName"]');
      input.focus();
      input.value = "Renamed and not saved";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    })()`);
      await refresh(page, fixture, "healthy");
      const kept = await page.eval(`(() => {
      const input = document.querySelector('[data-key="manage:monitorName"]');
      return input ? input.value : null;
    })()`);
      expect(kept === "Renamed and not saved", "the draft survives a refresh", kept);
      const posts = fixture.requests.filter((line) => line.startsWith("POST")).length;
      await click(page, "monitor-cancel");
      await page.wait(`document.querySelector('[data-key="monitor-form"]') === null`);
      expect(
        fixture.requests.filter((line) => line.startsWith("POST")).length === posts,
        "cancel sends nothing",
      );

      await click(page, "remove:sfs-web");
      await page.wait(
        `document.getElementById("confirm-dialog") !== null && document.getElementById("confirm-dialog").contains(document.activeElement)`,
      );
      const dialog = await page.eval(`(() => {
      const box = document.getElementById("confirm-dialog");
      return {
        labelled: Boolean(box.getAttribute("aria-labelledby") && document.getElementById(box.getAttribute("aria-labelledby"))),
        focusInside: box.contains(document.activeElement),
        text: box.textContent,
      };
    })()`);
      expect(dialog.labelled && dialog.focusInside, "the dialog is named and holds focus", dialog);
      await click(page, "confirm-cancel");
      await page.wait(`document.getElementById("confirm-dialog") === null`);
      expect(
        fixture.requests.filter((line) => line.startsWith("POST")).length === posts,
        "cancel removes nothing",
      );
      await close(page);
    },
  );

  /* ------------------------------------------------------------------ */
  /* Settings                                                            */
  /* ------------------------------------------------------------------ */

  await suite.scenario(
    "settings-1",
    "a page opened on any part of Settings loads that part",
    async () => {
      for (const [part, shown] of [
        ["installation", "WATCHDOG_ENABLED"],
        ["services", "Built-in monitors"],
        ["alerts", "Nostr direct message"],
        ["credentials", "cred-sfs-sender"],
        ["history", "fixture-4"],
      ]) {
        const page = await fresh("healthy", { hash: "settings/" + part });
        await page
          .wait(
            `!/Reading|Checking readiness|Loading/.test(document.getElementById("dashboard-main").textContent)`,
            8000,
          )
          .catch(() => {});
        const view = await snapshot(page);
        expect(
          has(view.text, shown),
          "settings/" + part + " shows its content after a direct load",
          view.text.slice(0, 400),
        );
        expect(
          !/Reading|could not be read/.test(view.text),
          "settings/" + part + " is neither loading nor failed",
          view.text.slice(0, 400),
        );
        expect(
          view.notices.length === 0,
          "settings/" + part + " reports no lost evidence",
          view.notices,
        );
        await close(page);
      }
    },
  );

  await suite.scenario(
    "settings-2",
    "a server with no saved catalog is read, not reported as a failure",
    async () => {
      const page = await fresh("new-install", { hash: "settings/services" });
      let view = await snapshot(page);
      expect(view.notices.length === 0, "nothing is reported as lost", view.notices);
      expect(
        has(view.text, "Built-in monitors") && !has(view.text, "could not be read"),
        "the built-in monitors are listed",
        view.text.slice(0, 400),
      );
      await go(page, "settings/alerts");
      await page.wait(`!document.getElementById("app").textContent.includes("Loading")`);
      const nostr = await row(page, "channel:smartflowsocial:marmot");
      expect(
        nostr && nostr.status[0].text === "Not configured" && nostr.status[0].tone === "plain",
        "an unset route is not configured, not a failure",
        nostr,
      );
      expect(
        nostr.buttons.every((button) => button.disabled),
        "a route that is not configured cannot be tested",
        nostr.buttons,
      );
      await go(page, "settings/history");
      view = await snapshot(page);
      expect(
        !has(view.text, "could not be read"),
        "an empty history is an empty history",
        view.text.slice(0, 300),
      );
      await close(page);
    },
  );

  await suite.scenario(
    "settings-3",
    "a server without its catalog seal key says so once and invents nothing",
    async () => {
      const refuse = { "/v1/operator/": [409, "seal_unconfigured"] };
      fixture.setFixture("healthy", { refuse });
      const page = await openSigned("settings/services");
      let view = await snapshot(page);
      expect(
        view.notices.length === 1 &&
          view.notices[0].tone !== "bad" &&
          has(view.notices[0].text, "no catalog seal key"),
        "one notice names the cause",
        view.notices,
      );
      expect(
        !has(view.text, "could not be refreshed"),
        "it is not reported as a failed refresh",
        view.notices,
      );
      expect(
        has(view.text, "Nothing here is known to be empty") && !has(view.text, "Built-in monitors"),
        "no service list is invented",
        view.text.slice(0, 400),
      );
      expect(
        (await page.eval(
          `document.querySelectorAll('[data-key^="edit:"], [data-key="monitor-form"]').length`,
        )) === 0,
        "nothing can be edited",
      );
      await go(page, "settings/installation");
      view = await snapshot(page);
      expect(
        has(view.text, "Not available without the catalog seal key") && !has(view.text, "Reading"),
        "installation is unavailable, not loading for ever",
        view.text.slice(0, 300),
      );
      await go(page, "settings/alerts");
      await page.wait(`!document.getElementById("app").textContent.includes("Loading")`);
      const nostr = await row(page, "channel:smartflowsocial:nip17");
      expect(
        nostr.status[0].text === "Unable to verify" && nostr.status[0].tone === "warn",
        "readiness is unknown, not ready and not unset",
        nostr,
      );
      const edit = await row(page, "alerts:smartflowsocial");
      expect(
        edit.buttons.every((button) => button.disabled),
        "a route that was not read cannot be edited",
        edit.buttons,
      );
      /* Everything outside Settings is read and says nothing about it. */
      await go(page, "overview");
      view = await snapshot(page);
      expect(
        view.notices.length === 0 && view.kpis.Running.value === "5",
        "the overview is unaffected",
        view.notices,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "settings-malformed",
    "a catalog document without its collections is not an empty service list",
    async () => {
      const page = await fresh("healthy", {
        hash: "settings/services",
        malform: {
          "/v1/operator/catalog": {
            revision: 4,
            document: JSON.stringify({ version: 1, projects: [{ id: "smartflowsocial" }] }),
          },
        },
      });
      const view = await snapshot(page);
      expect(
        has(view.text, "Nothing here is known to be empty") && !has(view.text, "Built-in monitors"),
        "a catalog without its collections is not shown as an empty service list",
        view.text.slice(0, 400),
      );
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-7",
    "dismissed historical failures are not active problems",
    async () => {
      const page = await fresh("dismissed-history");
      let view = await snapshot(page);
      const shown = deliveryIndicators(view);
      expect(
        shown.posture.label === "Clear" && shown.posture.tone === "ok",
        "overview delivery is clear when every failure is dismissed",
        shown.posture,
      );
      expect(!shown.nav.badge, "the navigation badge is empty", shown.nav);
      await go(page, "notifications");
      view = await snapshot(page);
      expect(
        view.kpis["Terminal failures"].value === "0",
        "terminal failures stay at zero",
        view.kpis["Terminal failures"],
      );
      expect(
        view.kpis.Dismissed.value === "2",
        "dismissed failures stay counted",
        view.kpis.Dismissed,
      );
      const allRows = await page.eval(
        `[...document.querySelectorAll('tr[data-key^="delivery:"]')].map((node) => node.textContent)`,
      );
      expect(
        allRows.every((text) => !/\bFailed\b/.test(text)),
        "the all filter does not list dismissed rows as Failed",
        allRows,
      );
      await page.eval(`document.querySelector('[data-key="delivery-chip:dismissed"]').click()`);
      await settle(page);
      const dismissed = await page.eval(
        `[...document.querySelectorAll('tr[data-key^="delivery:"]')].map((node) => node.textContent)`,
      );
      expect(
        dismissed.length === 2 && dismissed.every((text) => /Dismissed/.test(text)),
        "dismissed failures remain restorable under Dismissed",
        dismissed,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "readiness-5",
    "an environment recipient is not reported as unconfigured",
    async () => {
      const page = await fresh("env-route", { hash: "settings/alerts" });
      await page.wait(`!document.getElementById("app").textContent.includes("Checking readiness")`);
      const marmot = await channel(page, "smartflowsocial", "marmot");
      expect(
        marmot.status[0].text !== "Not configured",
        "Marmot is not called unconfigured when the environment holds the recipient",
        marmot,
      );
      expect(has(marmot.text, "environment"), "the source of the route is named", marmot);
      const nip17 = await channel(page, "smartflowsocial", "nip17");
      expect(
        nip17.status[0].text === "Ready" && nip17.status[0].tone === "ok",
        "NIP-17 identity can be ready without treating history as phone delivery",
        nip17,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "read-token",
    "the read token view claims only what it can read",
    async () => {
      const page = await fresh("healthy", { fail: [] });
      fixture.setFixture("read-only");
      await click(page, "refresh");
      await settle(page);
      const view = await snapshot(page);
      expect(
        view.banners.some((banner) =>
          has(banner.text, "Incident and delivery evidence need the operator token"),
        ),
        "the banner limits its claim",
        view.banners,
      );
      expect(
        view.posture.Incidents === undefined || view.posture.Incidents.tone !== "ok",
        "incidents are not called clear",
        view.posture.Incidents,
      );
      expect(
        view.nav.settings === undefined && view.nav.notifications === undefined,
        "operator sections are not offered",
        Object.keys(view.nav),
      );
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-8",
    "dismiss, restore and retry change the active failure list",
    async () => {
      const page = await fresh("delivery-matrix", { hash: "notifications" });
      await click(page, "dismiss:out-failed-web");
      await settle(page);
      let view = await snapshot(page);
      expect(
        has(view.text, "Dismissed."),
        "dismissing a failure offers undo",
        view.text.slice(0, 300),
      );
      expect(
        view.kpis["Terminal failures"].value === "2",
        "the dismissed failure leaves the active count",
        view.kpis["Terminal failures"],
      );
      await click(page, "undo-dismiss");
      await settle(page);
      view = await snapshot(page);
      expect(
        view.kpis["Terminal failures"].value === "3",
        "undo restores the failure to the active count",
        view.kpis["Terminal failures"],
      );
      await click(page, "retry:out-failed-web");
      await settle(page);
      const retried = await row(page, "delivery:out-failed-web");
      expect(
        retried && /Retrying|Queued/.test(retried.text),
        "retry moves the attempt out of a terminal failure",
        retried,
      );
      await page.eval(`document.querySelector('[data-key="delivery-chip:dismissed"]').click()`);
      await settle(page);
      await click(page, "restore:out-dismissed-1");
      await settle(page);
      view = await snapshot(page);
      expect(
        view.kpis.Dismissed.value === "1",
        "restoring a dismissed failure lowers the dismissed count",
        view.kpis.Dismissed,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "delivery-malformed",
    "a missing deliveries collection is not a clear delivery posture",
    async () => {
      const page = await fresh("healthy", {
        hash: "notifications",
        malform: { "/v1/outbox/evidence": {} },
      });
      const view = await snapshot(page);
      expect(
        view.posture.Delivery === undefined || view.posture.Delivery.tone !== "ok",
        "malformed delivery evidence is not called clear",
        view.posture,
      );
      expect(
        has(view.text, "unavailable") || has(view.text, "could not") || has(view.text, "not"),
        "the page says the delivery evidence was not read",
        view.text.slice(0, 400),
      );
      await close(page);
    },
  );

  await suite.scenario("session-1", "an expired operator session returns to sign-in", async () => {
    const page = await fresh("healthy");
    fixture.setFixture("healthy", { refuse: { "*": [401, "unauthorized"] } });
    await click(page, "refresh");
    await page.wait(`document.querySelector(".signin") !== null`, 8000);
    const text = await page.eval(`document.getElementById("app").textContent`);
    expect(has(text, "Operator console"), "the expired session shows sign-in", text.slice(0, 200));
    expect(!has(text, "Sign out"), "the dashboard is no longer shown", text.slice(0, 200));
    await close(page);
  });

  await suite.scenario(
    "conflict-1",
    "a catalog conflict keeps the draft and does not resubmit",
    async () => {
      const page = await fresh("healthy", { hash: "settings/services" });
      fixture.setFixture("healthy", {
        refuse: { "/v1/operator/monitors/pause": [409, "catalog publish conflict"] },
      });
      const before = fixture.requests.filter((line) =>
        line.startsWith("POST /v1/operator/monitors/pause"),
      ).length;
      await click(page, "pause:sfs-web");
      await page.wait(`document.body.textContent.includes("draft is kept")`, 8000);
      const posts = fixture.requests.filter((line) =>
        line.startsWith("POST /v1/operator/monitors/pause"),
      ).length;
      expect(posts === before + 1, "the conflicting write is sent once", {
        before,
        posts,
      });
      const text = await page.eval(`document.getElementById("app").textContent`);
      expect(
        has(text, "Reload and discard local changes"),
        "the conflict offers a reload",
        text.slice(0, 400),
      );
      expect(
        has(text, "Overwrite reviewed revision"),
        "an overwrite requires an explicit confirmation",
        text.slice(0, 400),
      );
      expect(
        has(text, "Your draft"),
        "the conflict compares the draft with the latest catalog",
        text,
      );
      expect(has(text, "Latest catalog"), "the latest stored values are named", text);
      await close(page);
    },
  );

  await suite.scenario(
    "conflict-2",
    "two tabs editing the same catalog cannot silently overwrite each other",
    async () => {
      const first = await fresh("healthy", { hash: "settings/services" });
      const second = await openSigned("settings/services");
      await second.wait(`document.querySelector('[data-key="pause:sfs-web"]') !== null`, 15000);
      const before = fixture.requests.filter((line) =>
        line.startsWith("POST /v1/operator/monitors/pause"),
      ).length;
      await click(first, "pause:sfs-web");
      await first.wait(`document.body.textContent.includes("Monitor paused")`, 8000);
      await click(second, "pause:nm-api");
      await second.wait(`document.body.textContent.includes("draft is kept")`, 8000);
      const posts = fixture.requests.filter((line) =>
        line.startsWith("POST /v1/operator/monitors/pause"),
      );
      expect(posts.length === before + 2, "each tab sent its own write once", {
        before,
        posts,
      });
      const text = await second.eval(`document.getElementById("app").textContent`);
      expect(
        has(text, "Reload and discard local changes"),
        "the second tab keeps the conflict",
        text.slice(0, 400),
      );
      await close(first);
      await close(second);
    },
  );

  await suite.scenario(
    "csp-2",
    "Base UI dialogs stay inside the enforced style policy",
    async () => {
      const page = await fresh("healthy", { hash: "settings/services" });
      await click(page, "remove:sfs-web");
      await page.wait(`document.getElementById("confirm-dialog") !== null`);
      const dialog = await page.eval(`({
        styles: document.querySelectorAll("style").length,
        csp: document.watchdogCsp || [],
        inline: [...document.querySelectorAll("[style]")].map((node) => node.getAttribute("style")),
      })`);
      expect(dialog.styles === 0, "the confirmation dialog injects no style element", dialog);
      expect(
        dialog.csp.length === 0,
        "the confirmation dialog records no CSP violation",
        dialog.csp,
      );
      await click(page, "confirm-cancel");
      await page.wait(`document.getElementById("confirm-dialog") === null`);
      await page.setViewport(390, 844);
      await click(page, "mobile-nav");
      await page.wait(`document.querySelector(".sheet") !== null`);
      const sheet = await page.eval(`({
        styles: document.querySelectorAll("style").length,
        csp: document.watchdogCsp || [],
      })`);
      expect(sheet.styles === 0, "the section sheet injects no style element", sheet);
      expect(sheet.csp.length === 0, "the section sheet records no CSP violation", sheet.csp);
      await page.eval(`(() => {
        const style = document.createElement("style");
        style.textContent = "body { outline: 3px solid red; }";
        document.head.appendChild(style);
      })()`);
      await delay(200);
      const blocked = await page.eval(`document.watchdogCsp || []`);
      expect(
        blocked.some((item) => String(item.directive).indexOf("style-src") === 0),
        "an unapproved style element is still blocked",
        blocked,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "session-3",
    "sign-out during a delayed mutation cannot rewrite the next session",
    async () => {
      const page = await fresh("delivery-matrix", { hash: "notifications" });
      fixture.setFixture("delivery-matrix", { delay: { "/v1/outbox/": 700 } });
      await click(page, "dismiss:out-failed-web");
      await click(page, "signout");
      await delay(900);
      const text = await page.eval(`document.getElementById("app").textContent`);
      expect(has(text, "Operator console"), "sign-out stays in place", text.slice(0, 200));
      expect(
        !has(text, "Dismissed."),
        "the delayed mutation does not restore operator state",
        text,
      );
      await close(page);
    },
  );

  await suite.scenario(
    "session-2",
    "a late refresh cannot reopen a signed-out console",
    async () => {
      const page = await fresh("healthy");
      fixture.setFixture("healthy", { delay: { "/v1/monitors": 700 } });
      await click(page, "refresh");
      await click(page, "signout");
      await delay(900);
      const text = await page.eval(`document.getElementById("app").textContent`);
      expect(
        has(text, "Operator console"),
        "sign-out stays in place after a late answer",
        text.slice(0, 200),
      );
      expect(
        !has(text, "Needs attention"),
        "late evidence does not restore the dashboard",
        text.slice(0, 200),
      );
      await close(page);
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
