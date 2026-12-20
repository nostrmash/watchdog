import assert from "node:assert/strict";
import test from "node:test";

/* The operator presentation model. Setup and status do not use it. */
const L = await import("../frontend/src/model/model.ts");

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

test("cached vendor feeds are stale coverage, not a healthy service", () => {
  const coverage = L.coverageOf({
    coverage: "unavailable",
    errorCode: "unavailable",
    advisoriesState: "cached",
    releasesState: "cached",
    advisoriesStale: true,
    releasesStale: true,
  });
  assert.equal(coverage.label, "Stale");
  assert.equal(coverage.key, "stale");
  assert.match(coverage.detail, /not a clean assessment/);
  assert.equal(
    L.coverageGap({
      enabled: true,
      status: "healthy",
      security: {
        coverage: "unavailable",
        errorCode: "unavailable",
        advisoriesState: "cached",
        releasesState: "cached",
      },
    }),
    true,
  );
});

test("a rejected vendor credential is named separately from a missing feed", () => {
  assert.equal(
    L.coverageOf({ coverage: "unavailable", errorCode: "permission_denied" }).label,
    "Credentials",
  );
  assert.equal(
    L.coverageOf({ coverage: "unavailable", errorCode: "rate_limited" }).label,
    "Rate limited",
  );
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
  assert.match(stage.deviceLabel, /Not observable/);
  assert.match(stage.deviceLabel, /not phone delivery/);
  assert.equal(stage.device, "unobservable");
  /* Acceptance is information. It is never shown in the colour of success. */
  assert.equal(L.deliveryKind("relay_accepted"), "info");
  assert.equal(L.deliveryKind("queued"), "warn");
  assert.equal(L.deliveryKind("retrying"), "warn");
  assert.equal(L.deliveryKind("failed"), "bad");
  assert.equal(L.deliveryKind("dead_letter"), "bad");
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

const attention = (fields) =>
  L.attentionItem(Object.assign({ kind: "warn", title: "API" }, fields));

test("an open incident stands for the down or degraded row of the same monitor only", () => {
  const same = { monitorId: "sfs-api", projectId: "sfs" };
  const items = L.dedupeAttention(
    L.sortAttention([
      attention({
        key: "incident:1",
        bucket: "incident_critical",
        topic: "availability",
        source: "incident",
        ...same,
      }),
      attention({ key: "down:sfs-api", bucket: "down", topic: "availability", ...same }),
      attention({ key: "stale:sfs-api", bucket: "stale", topic: "availability", ...same }),
      attention({ key: "security:sfs-api", bucket: "security", topic: "security", ...same }),
      attention({ key: "failed:out-1", bucket: "delivery", topic: "delivery", ...same }),
      /* The same monitor id in another project is another monitor. */
      attention({
        key: "down:other",
        bucket: "down",
        topic: "availability",
        monitorId: "sfs-api",
        projectId: "nm",
      }),
      /* The same name in another project is another monitor too. */
      attention({
        key: "degraded:nm-api",
        bucket: "degraded",
        topic: "availability",
        monitorId: "nm-api",
        projectId: "nm",
      }),
    ]),
  );
  assert.deepEqual(
    items.map((item) => item.key),
    [
      "incident:1",
      "down:other",
      "failed:out-1",
      "stale:sfs-api",
      "degraded:nm-api",
      "security:sfs-api",
    ],
  );
});

test("the same attention key is listed once and the order does not depend on the input order", () => {
  const rows = [
    attention({ key: "failed:b", bucket: "delivery", topic: "delivery", title: "B", sort: "b" }),
    attention({ key: "failed:a", bucket: "delivery", topic: "delivery", title: "A", sort: "a" }),
    attention({ key: "failed:a", bucket: "delivery", topic: "delivery", title: "A", sort: "a" }),
    attention({
      key: "incident:9",
      bucket: "incident",
      source: "incident",
      topic: "availability",
      title: "Z",
    }),
    attention({ key: "system", bucket: "impairment", title: "Incident evidence is unavailable" }),
  ];
  const forward = L.dedupeAttention(L.sortAttention(rows)).map((item) => item.key);
  const backward = L.dedupeAttention(L.sortAttention(rows.slice().reverse())).map(
    (item) => item.key,
  );
  assert.deepEqual(forward, ["failed:a", "failed:b", "system", "incident:9"]);
  assert.deepEqual(backward, forward);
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
  assert.equal(L.preferredTimelineRange([{ openedAt: now - 3 * 86_400_000 }], now), "7d");
  assert.equal(L.preferredTimelineRange([], now), "7d");
  assert.equal(L.attentionLabel({ bucket: "incident_critical" }), "Critical");
});

/* ------------------------------------------------------------------ */
/* Evidence                                                            */
/* ------------------------------------------------------------------ */

/* The model runs in its own context, so its objects are compared by value. */
const same = (actual, expected) => assert.deepEqual(JSON.parse(JSON.stringify(actual)), expected);
const NOW = Date.UTC(2026, 11, 19, 12, 0, 0);
const MINUTE = 60_000;
const HOUR = 3_600_000;
const DAY = 86_400_000;
const current = () => L.applyEvidence(L.emptyEvidence(), { ok: true }, NOW);
const stale = () =>
  L.applyEvidence(
    L.applyEvidence(L.emptyEvidence(), { ok: true }, NOW - 5 * MINUTE),
    { ok: false },
    NOW,
  );
const unavailable = () => L.applyEvidence(L.emptyEvidence(), { ok: false }, NOW);
const loading = () => L.emptyEvidence();

test("evidence has four states and each has its own words", () => {
  assert.equal(L.evidenceState(loading()), "loading");
  assert.equal(L.evidenceState(current()), "current");
  assert.equal(L.evidenceState(stale()), "stale");
  assert.equal(L.evidenceState(unavailable()), "unavailable");
  assert.equal(L.evidenceNote(current(), NOW), "");
  assert.equal(L.evidenceNote(loading(), NOW), "Loading");
  assert.equal(L.evidenceNote(unavailable(), NOW), "Unavailable");
  assert.equal(L.evidenceNote(stale(), NOW), "Last known 5 min ago");
});

test("a count keeps its number when stale, loses its green, and has no number when unread", () => {
  same(L.countCell(current(), 0, NOW), {
    state: "current",
    known: true,
    value: "0",
    kind: "ok",
    note: "",
  });
  assert.equal(L.countCell(current(), 3, NOW).kind, "bad");
  assert.equal(L.countCell(current(), 3, NOW, { nonzero: "warn" }).kind, "warn");
  assert.equal(L.countCell(current(), 3, NOW, { nonzero: "" }).kind, "");
  const old = L.countCell(stale(), 0, NOW);
  assert.equal(old.value, "0");
  assert.equal(old.kind, "warn");
  assert.equal(old.note, "Last known 5 min ago");
  const missing = L.countCell(unavailable(), 0, NOW);
  assert.equal(missing.known, false);
  assert.equal(missing.value, "\u2014");
  assert.equal(missing.note, "Unavailable");
  const early = L.countCell(loading(), 0, NOW);
  assert.equal(early.known, false);
  assert.equal(early.note, "Loading");
});

/* ------------------------------------------------------------------ */
/* Incidents                                                           */
/* ------------------------------------------------------------------ */

const critical = { id: "a", severity: "critical", openedAt: NOW - HOUR };
const warning = {
  id: "b",
  severity: "warning",
  openedAt: NOW - HOUR,
  ackedAt: NOW - MINUTE,
  silencedUntil: NOW + HOUR,
};

test("the incident summary never calls an unread or stale list clear", () => {
  const clear = L.incidentSummary(current(), [], NOW);
  assert.equal(clear.kind, "ok");
  assert.equal(clear.badge, null);
  assert.equal(clear.text, "No incident is open.");

  const early = L.incidentSummary(loading(), [], NOW);
  assert.equal(early.kind, "");
  assert.equal(early.badge, null);
  assert.doesNotMatch(early.text, /No incident is open/);

  const missing = L.incidentSummary(unavailable(), [], NOW);
  assert.equal(missing.kind, "warn");
  assert.equal(missing.badge.text, "?");
  assert.match(missing.text, /An empty list is not proof that nothing is open/);

  const oldZero = L.incidentSummary(stale(), [], NOW);
  assert.equal(oldZero.kind, "warn");
  assert.equal(oldZero.badge.text, "?");
  assert.match(
    oldZero.text,
    /Last known 5 min ago: no incident open\. This is not a current all-clear\./,
  );

  const oldOpen = L.incidentSummary(stale(), [critical, warning], NOW);
  assert.equal(oldOpen.badge.text, "2?");
  assert.equal(oldOpen.badge.label, "last known 2 open, not current");
  assert.match(oldOpen.text, /2 open incidents, 1 critical, 1 unacknowledged/);
});

test("open incidents are counted by severity, acknowledgement and silence", () => {
  const open = L.incidentSummary(current(), [critical, warning], NOW);
  same({ ...open.counts }, { open: 2, critical: 1, unacked: 1, silenced: 1 });
  assert.equal(open.kind, "bad");
  assert.equal(open.badge.text, "2");
  assert.equal(L.incidentSummary(current(), [warning], NOW).kind, "warn");
  /* A silence that has ended no longer counts. */
  const ended = { ...warning, silencedUntil: NOW - 1 };
  assert.equal(L.incidentSummary(current(), [ended], NOW).counts.silenced, 0);
});

test("a cut list of open incidents is a lower bound and says so", () => {
  const cut = L.incidentSummary(current(), [critical, warning], NOW, true);
  assert.equal(cut.cut, true);
  assert.equal(cut.badge.text, "2+");
  assert.match(cut.badge.label, /^at least 2 open incidents/);
  assert.match(cut.text, /Only the latest 2 are loaded, so the counts are a lower bound\./);
  assert.equal(L.incidentSummary(current(), [critical], NOW, false).badge.text, "1");
});

test("a cut history of resolved incidents is unknown before its oldest row, not empty", () => {
  const closed = [
    { openedAt: NOW - 2 * DAY, closedAt: NOW - 2 * DAY + HOUR },
    { openedAt: NOW - 9 * DAY, closedAt: NOW - 9 * DAY + HOUR },
  ];
  const cut = L.incidentHistory(current(), closed, true, 100);
  assert.equal(cut.truncated, true);
  assert.equal(cut.completeSince, NOW - 9 * DAY);
  assert.match(
    cut.note,
    /Only the latest 2 resolved incidents are loaded\. Earlier ones exist and are not shown\./,
  );
  const whole = L.incidentHistory(current(), closed, false, 100);
  assert.equal(whole.truncated, false);
  assert.equal(whole.completeSince, null);
  assert.equal(whole.note, "");
  assert.equal(L.incidentHistory(unavailable(), [], false, 100).state, "unavailable");
});

test("the timeline has one lane per affected monitor id and marks what is not loaded", () => {
  const model = L.timelineModel({
    now: NOW,
    range: "7d",
    incidents: [
      { id: "1", monitorId: "sfs-api", severity: "critical", openedAt: NOW - 9 * DAY },
      {
        id: "2",
        monitorId: "nm-api",
        severity: "warning",
        openedAt: NOW - 2 * DAY,
        closedAt: NOW - 2 * DAY + 6 * HOUR,
      },
      {
        id: "3",
        monitorId: "nm-api",
        severity: "warning",
        openedAt: NOW - DAY,
        closedAt: NOW - DAY + 30_000,
      },
      {
        id: "4",
        monitorId: "nm-api",
        severity: "critical",
        openedAt: NOW - DAY + MINUTE,
        closedAt: NOW - DAY + 2 * MINUTE,
      },
      /* Closed before the range began, so it is not drawn. */
      {
        id: "5",
        monitorId: "old",
        severity: "critical",
        openedAt: NOW - 20 * DAY,
        closedAt: NOW - 19 * DAY,
      },
    ],
    completeSince: NOW - 3 * DAY,
  });
  same(
    model.lanes.map((lane) => lane.monitorId),
    ["sfs-api", "nm-api"],
  );
  const [open] = model.lanes[0].marks;
  assert.equal(open.open, true);
  assert.equal(open.clippedStart, true);
  assert.equal(open.x0, 0);
  assert.equal(open.x1, 1);
  const marks = model.lanes[1].marks;
  assert.equal(marks.length, 2);
  assert.equal(marks[0].point, false);
  /* Two brief incidents a minute apart are one marker that says two. */
  assert.equal(marks[1].point, true);
  assert.equal(marks[1].count, 2);
  assert.equal(marks[1].severity, "critical");
  assert.ok(Math.abs(model.unknownUntil - 4 / 7) < 1e-9);
  assert.equal(model.completeSince, NOW - 3 * DAY);

  const asked = L.timelineModel({ now: NOW, range: "7d", incidents: [], extraLanes: ["sfs-web"] });
  same(
    asked.lanes.map((lane) => [lane.monitorId, lane.extra, lane.marks.length]),
    [["sfs-web", true, 0]],
  );
  assert.equal(L.timelineModel({ now: NOW, range: "24h", incidents: [] }).lanes.length, 0);
});

/* ------------------------------------------------------------------ */
/* History                                                             */
/* ------------------------------------------------------------------ */

test("a summary window says how many of its days have history behind it", () => {
  const today = Math.floor(NOW / DAY) * DAY;
  const days = Array.from({ length: 12 }, (_, index) => ({
    dayStart: today - index * DAY,
    checks: 1440,
    uptime: 1,
  }));
  const totals = { checks: 17280, down: 3, uptime: 0.9998, averageLatencyMs: 44 };
  const week = L.windowSummary("7d", totals, days, NOW);
  assert.equal(week.partial, false);
  assert.equal(week.coverage, "All 7 days recorded");
  const month = L.windowSummary("30d", totals, days, NOW);
  assert.equal(month.partial, true);
  assert.equal(month.recordedDays, 12);
  assert.equal(month.coverage, "12 of 30 days recorded");
  assert.equal(L.windowSummary("90d", totals, days, NOW).coverage, "12 of 90 days recorded");
  const none = L.windowSummary("30d", { checks: 0 }, [], NOW);
  assert.equal(none.uptime, null);
  assert.equal(none.coverage, "No checks recorded");
});

test("a day without stored checks is a gap, never zero and never full uptime", () => {
  const today = Math.floor(NOW / DAY) * DAY;
  const series = L.dailySeries(
    [
      { dayStart: today, checks: 10, uptime: 0.9 },
      { dayStart: today - 2 * DAY, checks: 0, uptime: 0 },
      { dayStart: today - 200 * DAY, checks: 10, uptime: 1 },
    ],
    NOW,
    90,
  );
  assert.equal(series.days.length, 90);
  assert.equal(series.firstDay, today - 89 * DAY);
  assert.equal(series.days[89], 0.9);
  assert.equal(series.days[87], null);
  assert.equal(series.days.filter((day) => day !== null).length, 1);
});

/* ------------------------------------------------------------------ */
/* Delivery posture                                                    */
/* ------------------------------------------------------------------ */

const rows = (...states) => states.map((state, index) => ({ id: "row-" + index, state }));
const posture = (attempts, failures, list, failed, counts) =>
  L.deliveryPosture(
    {
      attempts,
      failures,
      rows: list,
      failed: failed || [],
      failedCounts: counts || { active: (failed || []).length },
      limit: 40,
    },
    NOW,
  );

test("delivery posture is clear only when both sources are current and empty", () => {
  const clear = posture(current(), current(), rows("relay_accepted"));
  assert.equal(clear.label, "Clear");
  assert.equal(clear.kind, "ok");
  assert.equal(clear.badge, null);
  assert.equal(clear.detail, "Nothing queued or retrying \u00b7 no terminal failure");
});

test("delivery posture counts queued and failed alerts and ranks failure above sending", () => {
  const sending = posture(current(), current(), rows("queued", "retrying", "relay_accepted"));
  assert.equal(sending.label, "Sending");
  assert.equal(sending.kind, "warn");
  same(sending.badge, { text: "2", kind: "warn", label: "2 delivery problems" });

  const failing = posture(current(), current(), rows("queued"), [{ id: "f" }], { active: 12 });
  assert.equal(failing.label, "Failures");
  assert.equal(failing.kind, "bad");
  assert.equal(failing.failed, 12);
  same(failing.badge, { text: "13", kind: "bad", label: "13 delivery problems" });
  assert.equal(failing.detail, "1 alert queued or retrying \u00b7 12 terminal failures");
  assert.equal(posture(current(), current(), [], [{ id: "f" }]).badge.label, "1 delivery problem");
});

test("delivery posture names the source that is missing and never rounds it to clear", () => {
  const matrix = [
    [loading(), loading(), "Loading", ""],
    [unavailable(), unavailable(), "Unavailable", "warn"],
    [stale(), stale(), "Stale", "warn"],
    [current(), unavailable(), "Partial", "warn"],
    [unavailable(), current(), "Partial", "warn"],
    [current(), stale(), "Partial", "warn"],
    [current(), loading(), "Loading", "warn"],
  ];
  for (const [attempts, failures, label, kind] of matrix) {
    const result = posture(attempts, failures, []);
    assert.equal(result.label, label);
    assert.equal(result.kind, kind);
    assert.equal(result.current, false);
    assert.notEqual(result.kind, "ok");
    if (kind) assert.equal(result.badge.text, "?");
  }
  assert.match(posture(current(), unavailable(), []).detail, /failure totals unavailable/);
  assert.match(posture(unavailable(), current(), []).detail, /^Attempt history unavailable/);
  assert.match(
    posture(stale(), current(), []).detail,
    /^Attempt history last known 5 min ago: nothing queued or retrying/,
  );

  /* What is known still counts, as a lower bound. */
  const partial = posture(unavailable(), current(), rows("queued"), [{ id: "f" }, { id: "g" }]);
  assert.equal(partial.label, "Failures, partial");
  assert.equal(partial.kind, "bad");
  assert.equal(partial.active, 0);
  same(partial.badge, {
    text: "2?",
    kind: "bad",
    label: "2 delivery problems, not current",
  });
  const queued = posture(current(), unavailable(), rows("queued"), [{ id: "f" }]);
  assert.equal(queued.label, "Sending, partial");
  assert.equal(queued.failed, 0);
  assert.equal(queued.badge.text, "1?");
});

test("an attempt list at its limit says its count is of the latest attempts", () => {
  const full = Array.from({ length: 40 }, (_, index) => ({
    id: String(index),
    state: index ? "relay_accepted" : "queued",
  }));
  const result = posture(current(), current(), full);
  assert.equal(result.capped, true);
  assert.match(result.detail, /^1 alert queued or retrying in the latest 40 attempts/);
});

test("an alert without a known monitor has no invented project", () => {
  const monitors = [{ id: "sfs-web", name: "Web", projectId: "sfs" }];
  const projects = [{ id: "sfs", name: "SmartFlowSocial" }];
  const known = L.deliveryOrigin({ monitorId: "sfs-web" }, monitors, projects);
  assert.equal(known.name, "Web");
  assert.equal(known.project, "SmartFlowSocial");
  const gone = L.deliveryOrigin({ monitorId: "retired-monitor" }, monitors, projects);
  assert.equal(gone.name, "retired-monitor");
  assert.equal(gone.project, "");
});

/* ------------------------------------------------------------------ */
/* Alert channel readiness                                             */
/* ------------------------------------------------------------------ */

const route = { recipient: "npub1fixturerecipientonly", conversation: "direct" };
const joined = {
  sender: true,
  recipient: true,
  conversation: "direct",
  join: "joined",
  recipientTokenReady: true,
};
const nostr = (fields) =>
  L.channelReadiness(
    Object.assign(
      {
        transport: "nostr",
        route,
        routeState: "current",
        onboarding: joined,
        onboardingState: "current",
        onboardingAt: NOW - 5 * MINUTE,
        now: NOW,
        alertsEnabled: true,
      },
      fields,
    ),
  );

test("Nostr readiness names each state from its own evidence", () => {
  const ready = nostr({});
  same([ready.state, ready.label, ready.kind, ready.canTest], ["ready", "Ready", "ok", true]);
  assert.match(ready.target, /^Direct message to npub1fixtu/);

  const early = nostr({ onboarding: null, onboardingState: "loading" });
  same([early.state, early.label, early.kind, early.canTest], ["loading", "Loading", "", false]);

  const failed = nostr({ onboarding: null, onboardingState: "unavailable" });
  same([failed.state, failed.label, failed.canTest], ["unverified", "Unable to verify", false]);
  assert.equal(
    failed.reason,
    "The readiness request failed. Nothing is known about this conversation.",
  );

  const noToken = nostr({ onboarding: { ...joined, recipientTokenReady: false } });
  same([noToken.state, noToken.label], ["not_ready", "Not ready"]);
  assert.match(noToken.reason, /no push token is ready/);

  assert.match(nostr({ onboarding: { ...joined, join: "invited" } }).reason, /has not joined/);
  assert.match(
    nostr({ onboarding: { ...joined, sender: false } }).reason,
    /no usable sender credential/,
  );
  assert.match(
    nostr({ onboarding: { ...joined, conversation: "group", conversationAuthority: "local_only" } })
      .reason,
    /authority has not established it/,
  );

  const unset = nostr({ onboarding: { sender: false, recipient: false } });
  same(
    [unset.state, unset.label, unset.kind, unset.canTest],
    ["not_configured", "Not configured", "plain", false],
  );

  /* A join state the authority could not report is neither joined nor not joined. */
  const unknown = nostr({ onboarding: { ...joined, join: "not_observed" } });
  same([unknown.state, unknown.label], ["unverified", "Unable to verify"]);
  assert.match(unknown.reason, /not treated as joined or as not joined/);
});

test("an environment recipient is configured even when the catalog route is empty", () => {
  const envOnly = nostr({
    route: {},
    onboarding: {
      sender: true,
      recipient: false,
      conversation: "direct",
      join: "joined",
      recipientTokenReady: true,
      effective: {
        recipient: {
          configured: true,
          source: "environment",
          editable: false,
          fingerprint: "npub1f…ture",
        },
        sender: { configured: true, source: "environment" },
        marmotEnabled: true,
        nip17Enabled: true,
      },
    },
  });
  assert.notEqual(envOnly.state, "not_configured");
  assert.match(envOnly.reason, /environment/);
});

test("NIP-17 readiness does not require a Marmot join", () => {
  const nip17 = L.channelReadiness({
    transport: "nip17",
    route: {},
    routeState: "current",
    onboarding: {
      sender: true,
      recipient: false,
      join: "not_observed",
      effective: {
        recipient: { configured: true, source: "environment", fingerprint: "npub1f…ture" },
        sender: { configured: true, source: "environment" },
        nip17Enabled: true,
        marmotEnabled: false,
      },
    },
    onboardingState: "current",
    onboardingAt: NOW,
    now: NOW,
    alertsEnabled: true,
  });
  same([nip17.state, nip17.label, nip17.kind], ["ready", "Ready", "ok"]);
  assert.match(nip17.reason, /not phone delivery/);
});

test("a ready route whose evidence went stale stays testable and says last known", () => {
  const old = nostr({ onboardingState: "stale" });
  same([old.state, old.label, old.kind, old.canTest], ["stale", "Ready, last known", "warn", true]);
  assert.match(old.reason, /^Last known 5 min ago\. /);
  const oldBroken = nostr({ onboardingState: "stale", onboarding: { ...joined, join: "invited" } });
  same(
    [oldBroken.state, oldBroken.label, oldBroken.canTest],
    ["stale", "Not ready, last known", false],
  );
});

test("a project channel that the backend does not route is disabled, not ready", () => {
  const off = nostr({
    transport: "marmot",
    onboarding: {
      ...joined,
      effective: {
        recipient: { configured: true, source: "catalog", fingerprint: "npub1f…ture" },
        sender: { configured: true, source: "catalog" },
        channels: {
          marmot: { enabled: false, required: true, source: "environment" },
          nip17: { enabled: true, required: false, source: "environment" },
        },
        marmotEnabled: true,
        nip17Enabled: true,
      },
    },
  });
  same([off.state, off.label, off.kind], ["disabled", "Disabled", "plain"]);
  assert.match(off.reason, /not routed for this project/);
  assert.match(off.reason, /environment/);
});

test("alerts turned off make a ready route disabled, not failed, and keep the test", () => {
  const off = nostr({ alertsEnabled: false });
  same([off.state, off.label, off.kind, off.canTest], ["disabled", "Disabled", "plain", true]);
  assert.match(off.reason, /^Alerts are turned off for this installation\./);
  /* A route that was not ready keeps its own reason. */
  assert.equal(
    nostr({ alertsEnabled: false, onboarding: { ...joined, join: "invited" } }).label,
    "Not ready",
  );
});

test("an optional channel is not configured until something is saved, and then needs its parts", () => {
  const saved = (transport, routeFields, more) =>
    L.channelReadiness(
      Object.assign(
        {
          transport,
          route: routeFields,
          routeState: "current",
          credentialsKnown: true,
          credentials: [
            { id: "cred-a", usable: true },
            { id: "cred-b", usable: false },
          ],
          alertsEnabled: true,
          now: NOW,
        },
        more,
      ),
    );
  for (const transport of ["webhook", "telegram", "email"]) {
    const none = saved(transport, {});
    same([none.state, none.kind, none.canTest], ["not_configured", "plain", false]);
  }
  const hook = saved("webhook", {
    webhookUrl: "https:" + "//hooks.example.test/path?token=secret",
  });
  same([hook.state, hook.label, hook.canTest], ["ready", "Configured", true]);
  /* Only the host is shown. The path and query of a webhook can hold a secret. */
  assert.equal(hook.target, "POST to hooks.example.test");
  assert.equal(saved("webhook", { webhookUrl: "not a url" }).state, "not_ready");

  assert.equal(
    saved("telegram", { telegramCredential: "cred-a", telegramChat: "-100" }).label,
    "Configured",
  );
  assert.match(saved("telegram", { telegramCredential: "cred-a" }).reason, /chat id is missing/);
  assert.match(saved("telegram", { telegramChat: "-100" }).reason, /credential id is missing/);
  assert.equal(
    saved("telegram", { telegramCredential: "cred-x", telegramChat: "-100" }).reason,
    "Credential cred-x is not stored.",
  );
  assert.equal(
    saved("telegram", { telegramCredential: "cred-b", telegramChat: "-100" }).reason,
    "Credential cred-b is not usable.",
  );
  /* Without a credential list nothing is claimed about the credential. */
  assert.equal(
    saved(
      "telegram",
      { telegramCredential: "cred-x", telegramChat: "-100" },
      { credentialsKnown: false },
    ).state,
    "ready",
  );

  assert.match(
    saved("email", { emailCredential: "cred-a", emailRecipients: [] }).reason,
    /No email recipient is saved/,
  );
  assert.equal(
    saved("email", { emailCredential: "cred-a", emailRecipients: ["ops@example.test"] }).label,
    "Configured",
  );

  assert.equal(saved("webhook", {}, { routeState: "loading" }).label, "Loading");
  assert.equal(saved("webhook", {}, { routeState: "unavailable" }).label, "Unable to verify");
  const old = saved(
    "webhook",
    { webhookUrl: "https:" + "//hooks.example.test/x" },
    { routeState: "stale" },
  );
  same([old.state, old.label, old.kind], ["stale", "Configured, last known", "warn"]);
});

test("a heartbeat is fresh, stale or not received, from its own window", () => {
  assert.equal(
    L.heartbeatState({ receivedAt: NOW - 10_000, staleAfterSeconds: 180 }, NOW).label,
    "Fresh",
  );
  assert.equal(
    L.heartbeatState({ receivedAt: NOW - 10_000, staleAfterSeconds: 180, idle: true }, NOW).label,
    "Fresh, idle",
  );
  assert.equal(
    L.heartbeatState({ receivedAt: NOW - 200_000, staleAfterSeconds: 180 }, NOW).label,
    "Stale",
  );
  assert.equal(L.heartbeatState(null, NOW).label, "Not received");
});
