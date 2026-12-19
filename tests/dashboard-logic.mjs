import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import assert from "node:assert/strict";
import test from "node:test";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const source = readFileSync(join(root, "crates/watchdog-engine/src/ui/logic.js"), "utf8");
const document = {};
runInNewContext(source, { document });
const L = document.watchdogLogic;

test("a failed refresh after success keeps last evidence and marks it stale", () => {
  const first = L.applyEvidence(L.emptyEvidence(), { ok: true }, 1000);
  assert.equal(L.evidenceCurrent(first), true);
  const second = L.applyEvidence(first, { ok: false, error: "unavailable" }, 2000);
  assert.equal(second.ok, true);
  assert.equal(second.stale, true);
  assert.equal(second.failed, true);
  assert.equal(second.observedAt, 1000);
  assert.equal(L.evidenceCurrent(second), false);
});

test("unavailable evidence is not treated as healthy", () => {
  const missing = L.applyEvidence(L.emptyEvidence(), { ok: false }, 1000);
  assert.equal(missing.ok, false);
  assert.equal(L.evidenceKnown(missing), false);
  assert.equal(L.availabilityOf({ status: "unknown", enabled: true }).label, "Unknown");
});

test("recovery after a failed refresh restores current evidence", () => {
  const stale = L.applyEvidence(
    L.applyEvidence(L.emptyEvidence(), { ok: true }, 1000),
    { ok: false },
    2000,
  );
  const recovered = L.applyEvidence(stale, { ok: true }, 3000);
  assert.equal(L.evidenceCurrent(recovered), true);
  assert.equal(recovered.observedAt, 3000);
});

test("availability and security coverage stay independent", () => {
  const monitor = {
    enabled: true,
    status: "healthy",
    stale: false,
    security: { coverage: "unavailable", errorCode: "timeout" },
  };
  assert.equal(L.availabilityOf(monitor).label, "Healthy");
  assert.equal(L.coverageOf(monitor.security).label, "Unavailable");
  assert.equal(L.coverageGap(monitor), true);
  const down = {
    enabled: true,
    status: "down",
    security: { coverage: "unavailable", errorCode: "timeout" },
  };
  assert.equal(L.availabilityOf(down).label, "Down");
  assert.notEqual(L.availabilityOf(down).label, "Healthy");
});

test("missing advisory coverage is not a vulnerability claim", () => {
  const coverage = L.coverageOf({ coverage: "partial" });
  assert.match(coverage.detail, /not a clean bill of health/);
  assert.doesNotMatch(coverage.detail, /vulnerable/);
});

test("attention ordering puts critical incidents above security gaps", () => {
  const items = L.sortAttention([
    L.attentionItem({
      key: "security:alby",
      bucket: "security",
      kind: "warn",
      title: "Alby Hub",
      sort: "alby",
    }),
    L.attentionItem({
      key: "incident:1",
      bucket: "incident_critical",
      kind: "bad",
      title: "API",
      sort: "1",
    }),
    L.attentionItem({
      key: "down:web",
      bucket: "down",
      kind: "bad",
      title: "Web",
      sort: "web",
    }),
  ]);
  assert.deepEqual(
    items.map((item) => item.key),
    ["incident:1", "down:web", "security:alby"],
  );
});

test("summary counts are independent of a presentation cap", () => {
  const findings = Array.from({ length: 23 }, (_, index) => index);
  const shown = findings.slice(0, 8);
  const counts = L.countSummary(findings.length, shown.length);
  assert.equal(counts.total, 23);
  assert.equal(counts.shown, 8);
  assert.equal(counts.truncated, true);
  assert.equal(counts.label, "8 of 23");
});

test("partial history is not reported as complete uptime", () => {
  const days = Array.from({ length: 90 }, (_, index) => (index < 12 ? 1 : null));
  const coverage = L.uptimeCoverage(days);
  assert.equal(coverage.recorded, 12);
  assert.equal(coverage.partial, true);
  assert.match(L.uptimeCaption(coverage, "100.00%"), /12 of 90 days recorded/);
  assert.match(L.uptimeCaption(coverage, "100.00%"), /partial history/);
});

test("relay acceptance is not device delivery", () => {
  const stage = L.deliveryStage("relay_accepted", "relay_accepted", "relay_accepted");
  assert.equal(stage.outboxLabel, "Accepted by relay");
  assert.match(stage.deviceLabel, /not observable/);
  assert.equal(stage.device, "unobservable");
});

test("worker transport health is not read as missing delivery history", () => {
  const projects = L.transportProjects({
    contract: "watchdog-transport-health-v1",
    projects: [
      {
        projectId: "nostrmash",
        sampleStatus: "current",
        transports: {
          marmot: {
            health: "healthy",
            lastAcceptedMessageAt: 10,
            lastAcceptedPushAt: 11,
          },
        },
      },
    ],
  });
  assert.equal(projects[0].contract, "health");
  assert.equal(projects[0].channels[0].health, "healthy");
  assert.equal(projects[0].emptyHistorical, false);
});

test("native transport evidence keeps historical rows separate from readiness", () => {
  const projects = L.transportProjects({
    contract: "watchdog-transport-evidence-v1",
    projects: [{ projectId: "smartflowsocial", latestDeliveries: [] }],
  });
  assert.equal(projects[0].contract, "evidence");
  assert.equal(projects[0].emptyHistorical, true);
});

test("failed-alert totals use the reported count, not a capped list", () => {
  const counts = L.reportedCount(50, 73);
  assert.equal(counts.total, 73);
  assert.equal(counts.shown, 50);
  assert.equal(counts.truncated, true);
  assert.equal(counts.label, "50 of 73");
});

test("an open incident replaces the same monitor's status row", () => {
  const items = L.dedupeAttention(
    L.sortAttention([
      L.attentionItem({
        key: "incident:1",
        bucket: "incident",
        kind: "warn",
        title: "API",
        service: "API",
        sort: "1",
      }),
      L.attentionItem({
        key: "degraded:api",
        bucket: "degraded",
        kind: "warn",
        title: "API",
        service: "API",
        sort: "api",
      }),
      L.attentionItem({
        key: "security:api",
        bucket: "security",
        kind: "warn",
        title: "API",
        service: "API",
        sort: "api",
      }),
    ]),
  );
  assert.deepEqual(
    items.map((item) => item.key),
    ["incident:1", "security:api"],
  );
});

test("attention secondary order is numeric and stable", () => {
  const items = L.sortAttention([
    L.attentionItem({
      key: "security:13",
      bucket: "security",
      kind: "warn",
      title: "Coverage monitor 13",
      service: "Coverage monitor 13",
      project: "NostrMash",
    }),
    L.attentionItem({
      key: "security:2",
      bucket: "security",
      kind: "warn",
      title: "Coverage monitor 2",
      service: "Coverage monitor 2",
      project: "NostrMash",
    }),
  ]);
  assert.deepEqual(
    items.map((item) => item.key),
    ["security:2", "security:13"],
  );
});

test("a recent incident prefers a 24-hour timeline", () => {
  const now = 1_000_000;
  assert.equal(L.preferredTimelineRange([{ openedAt: now - 3_600_000 }], now), "24h");
  assert.equal(L.timelineSpan("24h"), 86400000);
  assert.equal(L.attentionLabel({ bucket: "incident_critical" }), "Critical");
});
