import { HOUR, DAY, ago, countPhrase } from "./logic.ts";
import type {
  AttentionFields,
  AttentionItem,
  CheckEvidence,
  DayEvidence,
  DeliveryRow,
  Evidence,
  EvidenceResult,
  EvidenceState,
  IncidentEvidence,
  MonitorEvidence,
  ProjectRef,
  ReadinessInput,
  SecurityEvidence,
  TransportPayload,
  WindowTotals,
} from "./types";

/* The presentation model of the operator console. Every view asks these
     functions what a piece of evidence means, so a stale or missing read is
     never shown as a healthy one in one place and a warning in another.
     Nothing here touches the page, so it runs under Node in the tests. */

/* ---------------------------------------------------------------- */
/* Evidence                                                          */
/* ---------------------------------------------------------------- */

/* One read of one source. `tried` is false until the first answer or
     failure, `ok` says a successful read is held, and `failed` says the
     latest attempt did not succeed. */
export function emptyEvidence(): Evidence {
  return { tried: false, ok: false, stale: false, failed: false, observedAt: 0, error: "" };
}

export function applyEvidence(
  previous: Evidence | null | undefined,
  result: EvidenceResult | null | undefined,
  now?: number,
): Evidence {
  const prior = previous || emptyEvidence();
  if (result && result.ok) {
    return {
      tried: true,
      ok: true,
      stale: false,
      failed: false,
      observedAt: now || Date.now(),
      error: "",
    };
  }
  return {
    tried: true,
    ok: prior.ok,
    stale: prior.ok,
    failed: true,
    observedAt: prior.observedAt,
    error: (result && result.error) || "unavailable",
  };
}

/* "loading": nothing was asked yet. "current": the latest read succeeded.
     "stale": an earlier read is held and the latest failed. "unavailable":
     no read has succeeded. */
export function evidenceState(evidence: Evidence | null | undefined): EvidenceState {
  if (!evidence || (!evidence.tried && !evidence.ok && !evidence.failed)) return "loading";
  if (evidence.ok && !evidence.failed && !evidence.stale) return "current";
  return evidence.ok ? "stale" : "unavailable";
}

export function evidenceCurrent(evidence: Evidence | null | undefined): boolean {
  return evidenceState(evidence) === "current";
}

export function evidenceKnown(evidence: Evidence | null | undefined): boolean {
  return Boolean(evidence && evidence.ok);
}

/* The words shown beside a value that is not current. */
export function evidenceNote(evidence: Evidence, now: number): string {
  const state = evidenceState(evidence);
  if (state === "current") return "";
  if (state === "loading") return "Loading";
  if (state === "unavailable") return "Unavailable";
  return "Last known " + ago(evidence.observedAt, now);
}

const EVIDENCE_ORDER: Record<EvidenceState, number> = {
  unavailable: 3,
  stale: 2,
  loading: 1,
  current: 0,
};

function asEvidenceState(value: string): EvidenceState {
  if (value === "unavailable" || value === "stale" || value === "loading" || value === "current") {
    return value;
  }
  return "unavailable";
}

export function worstEvidence(list: Array<Evidence | EvidenceState | string>): EvidenceState {
  let worst: EvidenceState = "current";
  for (const evidence of list) {
    const state = asEvidenceState(
      typeof evidence === "string" ? evidence : evidenceState(evidence),
    );
    if (EVIDENCE_ORDER[state] > EVIDENCE_ORDER[worst]) worst = state;
  }
  return worst;
}

/* A count read from one source. A stale zero keeps its number and loses
     its green. A count that was never read has no number at all. */
export function countCell(
  evidence: Evidence,
  count: number,
  now: number,
  tone?: { zero?: string; nonzero?: string },
) {
  const state = evidenceState(evidence);
  const shades = tone || {};
  if (state === "loading") {
    return { state, known: false, value: "\u2026", kind: "", note: "Loading" };
  }
  if (state === "unavailable") {
    return { state, known: false, value: "\u2014", kind: "warn", note: "Unavailable" };
  }
  const total = count || 0;
  if (state === "stale") {
    return {
      state,
      known: true,
      value: String(total),
      kind: "warn",
      note: evidenceNote(evidence, now),
    };
  }
  const zero = shades.zero === undefined ? "ok" : shades.zero;
  return {
    state,
    known: true,
    value: String(total),
    kind: total ? (shades.nonzero === undefined ? "bad" : shades.nonzero) : zero,
    note: "",
  };
}

/* ---------------------------------------------------------------- */
/* Monitors                                                          */
/* ---------------------------------------------------------------- */

export function availabilityOf(monitor: MonitorEvidence | null | undefined) {
  if (!monitor) return { kind: "", label: "Unknown", key: "unknown" };
  if (monitor.maintenance) return { kind: "info", label: "Maintenance", key: "maintenance" };
  if (monitor.status === "disabled" || monitor.enabled === false) {
    return { kind: "plain", label: "Paused", key: "paused" };
  }
  if (monitor.status === "down") return { kind: "bad", label: "Down", key: "down" };
  if (monitor.stale && monitor.status !== "down") {
    return { kind: "warn", label: "Stale", key: "stale" };
  }
  if (monitor.status === "degraded") return { kind: "warn", label: "Degraded", key: "degraded" };
  if (monitor.status === "misconfigured") {
    return { kind: "warn", label: "Misconfigured", key: "misconfigured" };
  }
  if (monitor.status === "healthy") return { kind: "ok", label: "Healthy", key: "healthy" };
  if (monitor.status === "unknown" || !monitor.status) {
    return { kind: "", label: "Unknown", key: "unknown" };
  }
  return { kind: "warn", label: "Unrecognized", key: "unrecognized" };
}

export function coverageOf(security: SecurityEvidence | null | undefined) {
  if (!security) return null;
  if (security.errorCode === "permission_denied") {
    return {
      kind: "warn",
      label: "Credentials",
      key: "unavailable",
      detail:
        "The vendor feed rejected the configured credential. Missing coverage is not a vulnerability and does not mean the service is down.",
    };
  }
  if (security.errorCode === "rate_limited") {
    return {
      kind: "warn",
      label: "Rate limited",
      key: "unavailable",
      detail:
        "The vendor feed is rate limited. Cached results are not current coverage, and missing coverage is not a vulnerability.",
    };
  }
  const cached = security.advisoriesState === "cached" || security.releasesState === "cached";
  if (cached && security.coverage !== "complete") {
    return {
      kind: "warn",
      label: "Stale",
      key: "stale",
      detail:
        "A cached vendor feed is still stored, and the latest refresh did not make coverage current. Stale evidence is not a clean assessment.",
    };
  }
  if (security.errorCode) {
    return {
      kind: "warn",
      label: "Unavailable",
      key: "unavailable",
      detail:
        "Vendor feed failed (" +
        security.errorCode +
        "). Missing coverage is not a vulnerability and does not mean the service is down.",
    };
  }
  if (security.advisoriesStale || security.releasesStale) {
    return {
      kind: "warn",
      label: "Stale",
      key: "stale",
      detail:
        security.advisoriesStale && security.releasesStale
          ? "The advisory feed and the release feed are both older than the freshness window."
          : security.advisoriesStale
            ? "The advisory feed is older than the freshness window. The release feed is current."
            : "The release feed is older than the freshness window. The advisory feed is current.",
    };
  }
  if (security.coverage === "complete") {
    return {
      kind: "ok",
      label: "Current",
      key: "current",
      detail: "Advisory and release feeds are complete and current.",
    };
  }
  if (security.coverage === "partial") {
    return {
      kind: "warn",
      label: "Incomplete",
      key: "incomplete",
      detail: "Coverage is incomplete. An incomplete feed is not a clean bill of health.",
    };
  }
  if (!security.coverage || security.coverage === "unknown") {
    return {
      kind: "",
      label: "Unknown",
      key: "unknown",
      detail: "Vendor coverage has not been established.",
    };
  }
  return {
    kind: "warn",
    label: security.coverage,
    key: security.coverage,
    detail: "Coverage is " + security.coverage + ". Incomplete evidence is not a clean assessment.",
  };
}

export function coverageGap(monitor: MonitorEvidence | null | undefined): boolean {
  if (!monitor || monitor.maintenance || monitor.status === "disabled" || !monitor.security) {
    return false;
  }
  const coverage = coverageOf(monitor.security);
  return Boolean(coverage && coverage.key !== "current");
}

export function uptimeCaption(
  coverage: { window: number; recorded: number; partial: boolean } | null | undefined,
  percentText?: string,
): string {
  if (!coverage || coverage.window === 0) return "No daily history";
  if (coverage.recorded === 0) return "No recorded days in " + coverage.window + "-day window";
  const base =
    coverage.recorded +
    " of " +
    coverage.window +
    " days recorded" +
    (percentText ? " \u00b7 " + percentText : "");
  return coverage.partial ? base + " \u00b7 partial history" : base;
}

/* The stored days of one monitor laid onto a window of `length` days that
     ends today. A day the server did not store stays null. It is never a
     zero and never full uptime. */
export function dailySeries(days: DayEvidence[] | null | undefined, now: number, length: number) {
  const today = Math.floor(now / DAY) * DAY;
  const first = today - (length - 1) * DAY;
  const series: Array<number | null> = Array.from({ length }, () => null);
  for (const day of Array.isArray(days) ? days : []) {
    const start = typeof day.dayStart === "number" ? day.dayStart : day.day;
    if (typeof start !== "number") continue;
    const index = Math.round((start - first) / DAY);
    if (index < 0 || index >= length || !day.checks) continue;
    series[index] = typeof day.uptime === "number" ? day.uptime : null;
  }
  return { firstDay: first, days: series };
}

/* One summary window of the detail view, with how much of the window has
     recorded history behind it. */
export function windowSummary(
  name: string,
  totals: WindowTotals | null | undefined,
  days: DayEvidence[] | null | undefined,
  now: number,
) {
  const lengths: Record<string, number> = { "24h": 1, "7d": 7, "30d": 30, "90d": 90 };
  const length = lengths[name] || 1;
  const row = totals || {};
  const checks = row.checks || 0;
  let recorded: number | null = null;
  if (length > 1) {
    const cutoff = Math.floor(now / DAY) * DAY - (length - 1) * DAY;
    recorded = (Array.isArray(days) ? days : []).filter(
      (day) => typeof day.dayStart === "number" && day.dayStart >= cutoff && (day.checks || 0) > 0,
    ).length;
  }
  const partial = recorded !== null && recorded < length;
  return {
    name,
    length,
    uptime: checks ? row.uptime : null,
    checks,
    down: row.down || 0,
    averageLatencyMs: checks ? row.averageLatencyMs : null,
    recordedDays: recorded,
    partial,
    coverage:
      checks === 0
        ? "No checks recorded"
        : recorded === null
          ? ""
          : partial
            ? recorded + " of " + length + " days recorded"
            : "All " + length + " days recorded",
  };
}

export function countSummary(total: number, shown: number) {
  const all = Math.max(0, total || 0);
  const visible = Math.max(0, Math.min(shown || 0, all));
  return {
    total: all,
    shown: visible,
    truncated: visible < all,
    label: visible < all ? visible + " of " + all : String(all),
  };
}

export function reportedCount(listed: number, reported: number | null | undefined) {
  const shown = Math.max(0, listed || 0);
  const total = typeof reported === "number" && reported >= shown ? reported : shown;
  return countSummary(total, shown);
}

/* ---------------------------------------------------------------- */
/* Incidents                                                         */
/* ---------------------------------------------------------------- */

export function incidentCounts(incidents: IncidentEvidence[] | null | undefined, now: number) {
  const list = Array.isArray(incidents) ? incidents : [];
  return {
    open: list.length,
    critical: list.filter((item) => item.severity === "critical").length,
    unacked: list.filter((item) => typeof item.ackedAt !== "number").length,
    silenced: list.filter(
      (item) => typeof item.silencedUntil === "number" && item.silencedUntil > now,
    ).length,
  };
}

export function openPhrase(counts: {
  open: number;
  critical: number;
  unacked: number;
  silenced: number;
}): string {
  if (counts.open === 0) return "no incident open";
  return (
    countPhrase(counts.open, "open incident", "open incidents") +
    (counts.critical ? ", " + counts.critical + " critical" : "") +
    (counts.unacked ? ", " + counts.unacked + " unacknowledged" : "") +
    (counts.silenced ? ", " + counts.silenced + " silenced" : "")
  );
}

/* What the open-incident list means right now: the sentence for the
     Incidents page, the tone, and the navigation badge. */
/* `cut` says the server held more open incidents than it listed, so every
     count here is a lower bound. */
export function incidentSummary(
  evidence: Evidence,
  incidents: IncidentEvidence[],
  now: number,
  cut?: boolean,
) {
  const state = evidenceState(evidence);
  const counts = incidentCounts(incidents, now);
  if (state === "loading") {
    return { state, counts, kind: "", badge: null, text: "Reading open incidents\u2026" };
  }
  if (state === "unavailable") {
    return {
      state,
      counts,
      kind: "warn",
      badge: { text: "?", kind: "warn", label: "open incidents unavailable" },
      text: "Open incidents could not be read. An empty list is not proof that nothing is open.",
    };
  }
  if (state === "stale") {
    return {
      state,
      counts,
      kind: "warn",
      badge: {
        text: counts.open ? counts.open + "?" : "?",
        kind: "warn",
        label: "last known " + counts.open + " open, not current",
      },
      text:
        "The latest incident read failed. Last known " +
        ago(evidence.observedAt, now) +
        ": " +
        openPhrase(counts) +
        ". This is not a current all-clear.",
    };
  }
  if (counts.open === 0) {
    return { state, counts, kind: "ok", badge: null, text: "No incident is open." };
  }
  const kind = counts.critical ? "bad" : "warn";
  const phrase = (cut ? "at least " : "") + openPhrase(counts);
  return {
    state,
    counts,
    kind,
    cut: Boolean(cut),
    badge: { text: counts.open + (cut ? "+" : ""), kind, label: phrase },
    text:
      phrase.charAt(0).toUpperCase() +
      phrase.slice(1) +
      "." +
      (cut
        ? " Only the latest " + counts.open + " are loaded, so the counts are a lower bound."
        : ""),
  };
}

/* How far back the loaded resolved incidents reach. The list is the latest
     `limit` by opening time, so when it is truncated everything opened before
     the oldest loaded row is unknown, not absent. */
export function incidentHistory(
  evidence: Evidence,
  closed: IncidentEvidence[],
  truncated: boolean,
  limit: number,
) {
  const list = Array.isArray(closed) ? closed : [];
  const state = evidenceState(evidence);
  let oldest = null;
  for (const incident of list) {
    if (typeof incident.openedAt !== "number") continue;
    if (oldest === null || incident.openedAt < oldest) oldest = incident.openedAt;
  }
  const cut = Boolean(truncated) && oldest !== null;
  return {
    state,
    loaded: list.length,
    limit: limit || 0,
    truncated: cut,
    completeSince: cut ? oldest : null,
    note: cut
      ? "Only the latest " +
        list.length +
        " resolved incidents are loaded. Earlier ones exist and are not shown."
      : "",
  };
}

export function timelineSpan(range: string): number {
  if (range === "24h") return DAY;
  if (range === "7d") return 7 * DAY;
  return 30 * DAY;
}

export function preferredTimelineRange(
  incidents: IncidentEvidence[] | null | undefined,
  now: number,
): string {
  const list = Array.isArray(incidents) ? incidents : [];
  let newest = null;
  for (const incident of list) {
    if (typeof incident.openedAt !== "number") continue;
    if (newest === null || incident.openedAt > newest) newest = incident.openedAt;
  }
  if (newest === null) return "7d";
  const age = now - newest;
  if (age <= DAY) return "24h";
  if (age <= 7 * DAY) return "7d";
  return "30d";
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function utcDay(at: number): string {
  const date = new Date(at);
  return MONTHS[date.getUTCMonth()] + " " + date.getUTCDate();
}

export function utcHour(at: number): string {
  return new Date(at).toISOString().slice(11, 16);
}

/* Axis ticks on UTC boundaries: every three hours over a day, every day
     over a week, every five days over a month. */
export function timelineTicks(range: string, start: number, now: number) {
  const step = range === "24h" ? 3 * HOUR : range === "7d" ? DAY : 5 * DAY;
  const ticks = [];
  const span = now - start;
  for (let at = Math.ceil(start / step) * step; at <= now; at += step) {
    ticks.push({
      at,
      x: (at - start) / span,
      label: range === "24h" ? utcHour(at) : utcDay(at),
    });
  }
  return ticks;
}

/* The incident timeline as plain numbers. Lanes are monitors that had an
     incident in the range, identified by monitor id, so two monitors with one
     name never share a lane. `x0` and `x1` are fractions of the range. An
     incident narrower than `minWidth` becomes a point, or joins a cluster of
     points, and is drawn as a marker rather than as a bar with a length. */
export function timelineModel(input: {
  now: number;
  range: string;
  minWidth?: number;
  maxLanes?: number;
  incidents?: IncidentEvidence[];
  extraLanes?: string[];
  completeSince?: number | null;
}) {
  const now = input.now;
  const range = input.range;
  const span = timelineSpan(range);
  const start = now - span;
  const minWidth = input.minWidth || 0.012;
  const maxLanes = input.maxLanes || 12;
  type LaneIncident = {
    id?: string;
    severity: string;
    open: boolean;
    openedAt: number;
    end: number;
    from: number;
    clippedStart: boolean;
  };
  type Lane = {
    monitorId: string;
    open: boolean;
    latest: number;
    incidents: LaneIncident[];
    extra?: boolean;
  };
  const byMonitor: Record<string, Lane> = {};
  const order: Lane[] = [];
  let shown = 0;
  for (const incident of input.incidents || []) {
    if (typeof incident.openedAt !== "number") continue;
    const open = typeof incident.closedAt !== "number";
    const end = open ? now : incident.closedAt;
    if (typeof end !== "number" || end < start || incident.openedAt > now) continue;
    const id = incident.monitorId || "";
    if (!byMonitor[id]) {
      byMonitor[id] = { monitorId: id, open: false, latest: 0, incidents: [] };
      order.push(byMonitor[id]);
    }
    const lane = byMonitor[id];
    lane.open = lane.open || open;
    lane.latest = Math.max(lane.latest, end);
    lane.incidents.push({
      id: incident.id,
      severity: incident.severity || "",
      open,
      openedAt: incident.openedAt,
      end,
      from: Math.max(incident.openedAt, start),
      clippedStart: incident.openedAt < start,
    });
    shown += 1;
  }
  for (const id of input.extraLanes || []) {
    if (byMonitor[id]) continue;
    byMonitor[id] = { monitorId: id, open: false, latest: 0, incidents: [], extra: true };
    order.push(byMonitor[id]);
  }
  order.sort(
    (left, right) =>
      Number(Boolean(left.extra)) - Number(Boolean(right.extra)) ||
      Number(right.open) - Number(left.open) ||
      right.latest - left.latest ||
      String(left.monitorId).localeCompare(String(right.monitorId)),
  );
  const lanes = order.slice(0, maxLanes).map((lane) => {
    const marks: Array<{
      ids: Array<string | undefined>;
      count: number;
      x0: number;
      x1: number;
      point: boolean;
      open: boolean;
      severity: string;
      clippedStart: boolean;
      openedAt: number;
      end: number;
    }> = [];
    const sorted = lane.incidents.slice().sort((left, right) => left.from - right.from);
    for (const incident of sorted) {
      const x0 = (incident.from - start) / span;
      const x1 = Math.min(1, (incident.end - start) / span);
      const point = x1 - x0 < minWidth;
      const previous = marks[marks.length - 1];
      if (point && previous && previous.point && x0 - previous.x1 < minWidth) {
        previous.x1 = x1;
        previous.count += 1;
        previous.ids.push(incident.id);
        previous.open = previous.open || incident.open;
        previous.end = incident.end;
        if (incident.severity === "critical") previous.severity = "critical";
        continue;
      }
      marks.push({
        ids: [incident.id],
        count: 1,
        x0,
        x1,
        point,
        open: incident.open,
        severity: incident.severity,
        clippedStart: incident.clippedStart,
        openedAt: incident.openedAt,
        end: incident.end,
      });
    }
    return {
      monitorId: lane.monitorId,
      open: lane.open,
      extra: Boolean(lane.extra),
      incidents: lane.incidents.length,
      marks,
    };
  });
  const unknownUntil =
    typeof input.completeSince === "number" && input.completeSince > start
      ? Math.min(1, (input.completeSince - start) / span)
      : 0;
  return {
    range,
    start,
    end: now,
    lanes,
    hiddenLanes: order.length - lanes.length,
    incidents: shown,
    ticks: timelineTicks(range, start, now),
    unknownUntil,
    completeSince: unknownUntil ? input.completeSince : null,
  };
}

/* ---------------------------------------------------------------- */
/* Latency chart                                                     */
/* ---------------------------------------------------------------- */

export function niceCeiling(value: number): number {
  if (!(value > 0)) return 1;
  const power = Math.pow(10, Math.floor(Math.log10(value)));
  for (const step of [1, 2, 2.5, 5, 10]) {
    if (value <= step * power) return step * power;
  }
  return 10 * power;
}

/* Individual checks placed by the time they ran. A check with no latency
     is a gap with a marker, never a zero. Nothing is averaged or smoothed. */
export function latencyModel(checks: CheckEvidence[] | null | undefined) {
  const list = (Array.isArray(checks) ? checks : [])
    .filter((check): check is CheckEvidence & { at: number } =>
      Boolean(check && typeof check.at === "number"),
    )
    .slice()
    .sort((left, right) => left.at - right.at);
  const timed = list.filter(
    (check): check is CheckEvidence & { at: number; latencyMs: number } =>
      typeof check.latencyMs === "number",
  );
  if (timed.length < 2) return null;
  const first = list[0]?.at;
  const last = list[list.length - 1]?.at;
  if (typeof first !== "number" || typeof last !== "number") return null;
  const span = Math.max(last - first, 1);
  const latencies = timed.map((check) => check.latencyMs);
  const peak = Math.max(...latencies);
  const low = Math.min(...latencies);
  const top = niceCeiling(peak);
  const segments = [];
  const missing = [];
  let segment = [];
  for (const check of list) {
    const x = (check.at - first) / span;
    if (typeof check.latencyMs !== "number") {
      missing.push({ x, at: check.at, status: check.status || "unknown" });
      if (segment.length) segments.push(segment);
      segment = [];
      continue;
    }
    segment.push({
      x,
      y: check.latencyMs / top,
      at: check.at,
      ms: check.latencyMs,
      status: check.status || "",
    });
  }
  if (segment.length) segments.push(segment);
  return {
    first,
    last,
    top,
    peak,
    low,
    samples: timed.length,
    missing,
    segments,
    yTicks: [0, top / 2, top],
  };
}

/* ---------------------------------------------------------------- */
/* Attention queue                                                   */
/* ---------------------------------------------------------------- */

const ATTENTION_RANK: Record<string, number> = {
  incident_critical: 0,
  down: 1,
  delivery: 2,
  impairment: 3,
  incident: 4,
  stale: 5,
  degraded: 6,
  security: 7,
  update: 8,
  warning: 9,
};

const ATTENTION_LABEL: Record<string, string> = {
  incident_critical: "Critical",
  down: "Down",
  impairment: "Impaired",
  incident: "Incident",
  stale: "Stale",
  degraded: "Degraded",
  security: "Coverage",
  delivery: "Delivery",
  update: "Update available",
};

export function attentionLabel(item: { bucket?: string } | null | undefined): string {
  return (item?.bucket && ATTENTION_LABEL[item.bucket]) || "Warning";
}

/* `monitorId` and `projectId` are the identity of the thing in trouble.
     `topic` distinguishes availability, security, updates, delivery and
     system issues. `source` is "incident" for an incident row. */
export function attentionItem(fields: AttentionFields): AttentionItem {
  return {
    key: fields.key,
    rank: ATTENTION_RANK[fields.bucket] ?? 9,
    bucket: fields.bucket,
    kind: fields.kind,
    title: fields.title,
    monitorId: fields.monitorId || "",
    projectId: fields.projectId || "",
    topic: fields.topic || "system",
    source: fields.source || "",
    project: fields.project || "",
    detail: fields.detail || "",
    age: fields.age || "",
    action: fields.action,
    sort: fields.sort || fields.title || fields.key,
  };
}

export function sortAttention(items: AttentionItem[]): AttentionItem[] {
  const order: Intl.CollatorOptions = { numeric: true, sensitivity: "base" };
  return items.slice().sort((left, right) => {
    return (
      left.rank - right.rank ||
      String(left.project).localeCompare(String(right.project), undefined, order) ||
      String(left.title).localeCompare(String(right.title), undefined, order) ||
      String(left.sort).localeCompare(String(right.sort), undefined, order) ||
      String(left.key).localeCompare(String(right.key), undefined, order)
    );
  });
}

/* An open incident and the down or degraded row of the same monitor in the
     same project are one problem, so the incident stands for both. Nothing
     else is merged: a
     delivery failure, a security gap and a monitor of the same name in
     another project each keep their own row. */
export function dedupeAttention(items: AttentionItem[]): AttentionItem[] {
  const identity = (item: AttentionItem) => item.projectId + "\n" + item.monitorId;
  const covered: Record<string, boolean> = {};
  for (const item of items) {
    if (item.source === "incident" && item.monitorId) covered[identity(item)] = true;
  }
  const seen: Record<string, boolean> = {};
  return items.filter((item) => {
    if (seen[item.key]) return false;
    seen[item.key] = true;
    if (item.source === "incident" || item.topic !== "availability") return true;
    /* A monitor whose checks stopped is a different problem from its outage. */
    if (item.bucket !== "down" && item.bucket !== "degraded") return true;
    return !(item.monitorId && covered[identity(item)]);
  });
}

/* ---------------------------------------------------------------- */
/* Delivery                                                          */
/* ---------------------------------------------------------------- */

export function outboxLabel(state: string | null | undefined): string {
  if (state === "relay_accepted") return "Accepted by relay";
  if (state === "queued") return "Queued";
  if (state === "retrying") return "Retrying";
  if (state === "failed" || state === "dead_letter") return "Failed";
  if (state === "dismissed") return "Dismissed";
  if (state === "uncertain") return "Uncertain";
  return state ? state.replace(/_/g, " ") : "Unknown";
}

const STAGE_WORDS: Record<string, string> = {
  published: "Accepted by relay",
  push_trigger_accepted: "Trigger accepted by relay",
  relay_accepted: "Accepted by relay",
  failed: "Failed",
  dead_letter: "Failed",
  queued: "Queued",
  retrying: "Retrying",
  not_submitted: "Not submitted",
  prepared: "Prepared",
  accepted_pending: "Accepted, pending",
  rejected: "Rejected",
  completion_unknown: "Completion unknown",
  unknown: "Unknown",
  not_required: "Not required",
  not_attempted: "Not attempted",
  token_unavailable: "Token unavailable",
  pending: "Pending",
  publication_attempted: "Publication attempted",
  expired: "Expired",
  unobservable: "Unobservable",
  terminal_failure: "Terminal failure",
};

export function stageLabel(value: string): string {
  return STAGE_WORDS[value] || String(value).replace(/_/g, " ");
}

export function deliveryStage(state: string | null | undefined, message?: string, push?: string) {
  const outbox = state || "unknown";
  return {
    outbox: outbox,
    outboxLabel: outboxLabel(outbox),
    message: message || "",
    messageLabel: message ? stageLabel(message) : "No evidence",
    push: push || "",
    pushLabel: push ? stageLabel(push) : "No evidence",
    device: "unobservable",
    deviceLabel: "Not observable. Relay acceptance and push triggers are not phone delivery.",
    relayAccepted: outbox === "relay_accepted" || message === "relay_accepted",
  };
}

export function knownDeliveryState(state: string | null | undefined): boolean {
  return (
    state === "queued" ||
    state === "relay_accepted" ||
    state === "retrying" ||
    state === "failed" ||
    state === "dead_letter" ||
    state === "dismissed"
  );
}

export function deliveryKind(state: string | null | undefined): string {
  /* An alert still on its way is a warning. One that was given up is a failure. */
  if (state === "retrying" || state === "queued") return "warn";
  if (state === "failed" || state === "dead_letter") return "bad";
  if (state === "relay_accepted") return "info";
  if (state === "dismissed") return "plain";
  if (state === "uncertain" || !state || state === "unknown") return "warn";
  return "warn";
}

/* A stored alert is a test when its monitor id is `test-` and a project
     id, and an incident alert when it names an incident. Anything else is
     left unclassified instead of guessed. */
export function deliveryOrigin(
  row: DeliveryRow,
  monitors?: MonitorEvidence[],
  projects?: ProjectRef[],
) {
  const monitor = (monitors || []).find((item) => item.id === row.monitorId);
  if (monitor) {
    const project = (projects || []).find((item) => item.id === monitor.projectId);
    return {
      type: row.incidentId ? "Incident alert" : "Alert",
      name: monitor.name || monitor.id || "Unknown monitor",
      monitorId: monitor.id || "",
      project: project ? project.name || monitor.projectId || "" : monitor.projectId || "",
      known: true,
    };
  }
  const tested = (projects || []).find((item) => "test-" + item.id === row.monitorId);
  if (tested) {
    return {
      type: "Test alert",
      name: "Test alert",
      monitorId: "",
      project: tested.name || tested.id || "",
      known: true,
    };
  }
  return {
    type: row.incidentId ? "Incident alert" : "Alert",
    name: row.monitorId || "Unknown monitor",
    monitorId: "",
    project: "",
    known: false,
  };
}

export type DeliveryEvidenceInput = {
  attempts: Evidence;
  failures: Evidence;
  dismissed: Evidence;
  rows?: DeliveryRow[];
  failed?: Array<DeliveryRow & { lastError?: string | null }>;
  dismissedRows?: Array<DeliveryRow & { lastError?: string | null }>;
};

/* Current active failures win over a stale dismissal list. A stale source
   cannot hide a restored failure, and contradictory current sources stay
   visibly uncertain instead of being merged into a guessed state. */
export function reconcileDeliveryEvidence(input: DeliveryEvidenceInput) {
  const attempts = evidenceState(input.attempts);
  const failures = evidenceState(input.failures);
  const dismissedState = evidenceState(input.dismissed);
  const failedNow = new Set((input.failed || []).map((row) => row.id).filter(Boolean) as string[]);
  const dismissedNow = new Set(
    (input.dismissedRows || []).map((row) => row.id).filter(Boolean) as string[],
  );
  const uncertain: string[] = [];
  if (failures !== "current" || dismissedState !== "current" || attempts !== "current") {
    uncertain.push("One or more delivery sources are not current.");
  }
  const sourceRows = [...(input.rows || [])];
  for (const alert of input.failed || []) {
    if (alert.id && !sourceRows.some((row) => row.id === alert.id)) sourceRows.push(alert);
  }
  for (const alert of input.dismissedRows || []) {
    if (alert.id && !sourceRows.some((row) => row.id === alert.id)) sourceRows.push(alert);
  }
  const rows = sourceRows.map((row) => {
    const id = row.id || "";
    const active = failures === "current" && failedNow.has(id);
    const dismissed = dismissedState === "current" && dismissedNow.has(id);
    if (attempts === "current" && (row.state === "retrying" || row.state === "queued")) {
      if (active || dismissed) {
        uncertain.push(
          id + " is queued or retrying while a terminal failure record is also current.",
        );
        return { id, state: "uncertain", uncertain: true };
      }
      return { id, state: row.state, uncertain: false };
    }
    if (active && dismissed) {
      uncertain.push(id + " is listed as both an active failure and a dismissal.");
      return { id, state: "uncertain", uncertain: true };
    }
    if (active) return { id, state: "failed", uncertain: false };
    if (dismissed) return { id, state: "dismissed", uncertain: false };
    if (row.dismissedAt && dismissedState !== "current") {
      uncertain.push(id + " has a dismissal timestamp from incomplete evidence.");
      return { id, state: "uncertain", uncertain: true };
    }
    if (dismissedState !== "current" && dismissedNow.has(id) && failures === "current") {
      return { id, state: "uncertain", uncertain: true };
    }
    const known = Boolean(row.state && knownDeliveryState(row.state));
    if (row.state && !known) {
      uncertain.push(id + " has an unrecognized delivery state.");
      return { id, state: "uncertain", uncertain: true };
    }
    return {
      id,
      state: row.state || "unknown",
      uncertain: false,
    };
  });
  return {
    rows,
    uncertain: uncertain.length > 0,
    notes: uncertain,
    failedNow,
    dismissedNow,
  };
}

/* The delivery line of the posture panel. Attempt history and failure
     totals are two reads. The line is green only when both are current and
     both are clear. */
export function deliveryPosture(
  input: {
    attempts: Evidence;
    failures: Evidence;
    dismissed?: Evidence;
    rows?: DeliveryRow[];
    failed?: Array<DeliveryRow & { lastError?: string | null }>;
    dismissedRows?: Array<DeliveryRow & { lastError?: string | null }>;
    failedCounts?: { active?: number };
    limit?: number;
  },
  now: number,
) {
  const reconciled = reconcileDeliveryEvidence({
    attempts: input.attempts,
    failures: input.failures,
    dismissed:
      input.dismissed ||
      ({
        tried: true,
        ok: true,
        stale: false,
        failed: false,
        observedAt: now,
        error: "",
      } satisfies Evidence),
    rows: input.rows,
    failed: input.failed,
    dismissedRows: input.dismissedRows,
  });
  const attempts = evidenceState(input.attempts);
  const failures = evidenceState(input.failures);
  const rows = reconciled.rows;
  const active = rows.filter(
    (row) => row && (row.state === "retrying" || row.state === "queued"),
  ).length;
  const unrecognized = rows.filter((row) => row && row.uncertain).length;
  const counts = input.failedCounts || {};
  const failed = reportedCount((input.failed || []).length, counts.active).total;
  const capped = Boolean(input.limit) && (input.rows || []).length >= (input.limit || 0);
  const attemptsKnown = attempts === "current" || attempts === "stale";
  const failuresKnown = failures === "current" || failures === "stale";
  const knownActive = attemptsKnown ? active : 0;
  const knownFailed = failuresKnown ? failed : 0;
  const attemptText =
    attempts === "loading"
      ? "Reading attempt history"
      : attempts === "unavailable"
        ? "Attempt history unavailable"
        : (attempts === "stale"
            ? "Attempt history last known " + ago(input.attempts.observedAt, now) + ": "
            : "") +
          (active
            ? countPhrase(active, "alert queued or retrying", "alerts queued or retrying")
            : attempts === "stale"
              ? "nothing queued or retrying"
              : "Nothing queued or retrying") +
          (capped ? " in the latest " + rows.length + " attempts" : "");
  const failureText =
    failures === "loading"
      ? "reading failure totals"
      : failures === "unavailable"
        ? "failure totals unavailable"
        : (failures === "stale"
            ? "failure totals last known " + ago(input.failures.observedAt, now) + ": "
            : "") +
          (failed
            ? countPhrase(failed, "terminal failure", "terminal failures")
            : "no terminal failure");
  const worst = worstEvidence([attempts, failures]);
  const current = worst === "current";
  let kind;
  let label;
  if (attempts === "loading" && failures === "loading") {
    kind = "";
    label = "Loading";
  } else if (knownFailed > 0) {
    kind = "bad";
    label = current ? "Failures" : "Failures, partial";
  } else if (knownActive > 0) {
    kind = "warn";
    label = current ? "Sending" : "Sending, partial";
  } else if (!current) {
    kind = "warn";
    label =
      attempts === "unavailable" && failures === "unavailable"
        ? "Unavailable"
        : worst === "loading"
          ? "Loading"
          : attempts === failures
            ? "Stale"
            : "Partial";
  } else if (unrecognized > 0 || reconciled.uncertain) {
    kind = "warn";
    label =
      unrecognized > 0 &&
      !reconciled.notes.some((note) => /disagree|incomplete|both|queued/.test(note))
        ? "Unrecognized"
        : "Uncertain";
  } else if (capped && knownActive === 0 && knownFailed === 0) {
    kind = "warn";
    label = "Uncertain";
  } else {
    kind = "ok";
    label = "Clear";
  }
  const total = knownActive + knownFailed;
  const uncertainClear = kind === "warn" && (label === "Uncertain" || label === "Unrecognized");
  return {
    state: worst,
    current,
    kind,
    label,
    detail: attemptText + " \u00b7 " + failureText,
    active: knownActive,
    failed: knownFailed,
    total,
    attempts,
    failures,
    capped,
    badge:
      kind === ""
        ? null
        : total > 0
          ? {
              text: String(total) + (current && !uncertainClear ? "" : "?"),
              kind: knownFailed > 0 ? "bad" : "warn",
              label:
                countPhrase(total, "delivery problem", "delivery problems") +
                (current && !uncertainClear ? "" : ", not current"),
            }
          : current && !uncertainClear
            ? null
            : {
                text: "?",
                kind: "warn",
                label: uncertainClear
                  ? "delivery evidence is uncertain"
                  : "delivery evidence is not current",
              },
  };
}

/* ---------------------------------------------------------------- */
/* Alert channel readiness                                           */
/* ---------------------------------------------------------------- */

const JOIN_REASON: Record<string, string> = {
  tokens_missing: "The recipient has joined, and no push token is ready.",
  invited: "An invitation was sent. The recipient has not joined.",
  invitation_cancelled: "The invitation was cancelled.",
  not_joined: "The authority has not seen the recipient join.",
};

export function shortKey(value: unknown): string {
  const text = String(value || "");
  return text.length > 20 ? text.slice(0, 10) + "\u2026" + text.slice(-6) : text;
}

export type ChannelReadiness = {
  state: string;
  kind: string;
  label: string;
  reason: string;
  target: string;
  configured: boolean;
  canTest: boolean;
};

export function channel(
  state: string,
  kind: string,
  label: string,
  reason: string,
  more?: { target?: string; configured?: boolean; canTest?: boolean },
): ChannelReadiness {
  return {
    state,
    kind,
    label,
    reason,
    target: more?.target || "",
    configured:
      more?.configured ??
      (state !== "not_configured" && state !== "loading" && state !== "unverified"),
    canTest: more?.canTest ?? state === "ready",
  };
}

export function nostrReadiness(input: ReadinessInput): ChannelReadiness {
  const route = input.route || {};
  const target = route.recipient
    ? (route.conversation === "group"
        ? "Group" + (route.groupName ? " \u201c" + route.groupName + "\u201d" : "")
        : "Direct message") +
      " to " +
      shortKey(route.recipient)
    : "";
  const read = input.onboardingState;
  if (read === "loading") {
    return channel("loading", "", "Loading", "Reading the conversation state.", { target });
  }
  if (read === "unavailable" || !input.onboarding) {
    return channel(
      "unverified",
      "warn",
      "Unable to verify",
      "The readiness request failed. Nothing is known about this conversation.",
      { target },
    );
  }
  const seen = input.onboarding;
  let result: ChannelReadiness;
  const effective = seen.effective || {};
  const runtimeRecipient = Boolean(
    seen.recipient || (effective.recipient && effective.recipient.configured),
  );
  const runtimeSender = Boolean(seen.sender || (effective.sender && effective.sender.configured));
  const nip17 = input.transport === "nip17";
  const channelState = nip17 ? effective.channels?.nip17 : effective.channels?.marmot;
  const globallyOff = nip17 ? effective.nip17Enabled === false : effective.marmotEnabled === false;
  const projectOff = channelState?.enabled === false;
  if ((nip17 || input.transport === "marmot") && (globallyOff || projectOff)) {
    const name = nip17 ? "NIP-17" : "Marmot";
    const source = channelState?.source ? " Source: " + channelState.source + "." : "";
    result = channel(
      "disabled",
      "plain",
      "Disabled",
      globallyOff
        ? name + " delivery is turned off for this installation." + source
        : name + " is not routed for this project." + source,
    );
  } else if (!runtimeRecipient) {
    result = channel(
      "not_configured",
      "plain",
      "Not configured",
      runtimeSender
        ? "No recipient public key is configured for this project."
        : "No sender or recipient is configured for this project.",
    );
  } else if (!runtimeSender) {
    result = channel(
      "not_ready",
      "warn",
      "Not ready",
      "The project has no usable sender credential.",
    );
  } else if (nip17) {
    result = channel(
      "ready",
      "ok",
      "Ready",
      (effective.recipient && effective.recipient.source === "environment"
        ? "The recipient is configured in the environment and is not edited here. "
        : "") + "NIP-17 identity is configured. Relay acceptance is not phone delivery.",
    );
  } else if (seen.conversation === "group" && seen.conversationAuthority === "local_only") {
    result = channel(
      "not_ready",
      "warn",
      "Not ready",
      "The group is saved only on this server. The authority has not established it.",
    );
  } else if (seen.join === "joined" && seen.recipientTokenReady === true) {
    result = channel("ready", "ok", "Ready", "The recipient has joined and a push token is ready.");
  } else if (seen.join === "joined") {
    result = channel("not_ready", "warn", "Not ready", JOIN_REASON.tokens_missing || "");
  } else if (seen.join && JOIN_REASON[seen.join]) {
    result = channel("not_ready", "warn", "Not ready", JOIN_REASON[seen.join] || "");
  } else {
    result = channel(
      "unverified",
      "warn",
      "Unable to verify",
      "The conversation authority could not be read" +
        (seen.join ? " (" + String(seen.join).replace(/_/g, " ") + ")" : "") +
        ". This is not treated as joined or as not joined.",
    );
  }
  if (!result.target) {
    const print =
      (effective.recipient && effective.recipient.fingerprint) ||
      (seen.recipientKey ? shortKey(seen.recipientKey) : "");
    result.target = print ? (nip17 ? "Direct message to " : "Recipient ") + print : target;
  } else {
    result.target = target;
  }
  if (
    effective.recipient &&
    effective.recipient.source === "environment" &&
    result.state !== "not_configured"
  ) {
    result.reason =
      "Configured in the environment, not in the editable catalog. " + (result.reason || "");
  }
  if (read === "stale") {
    const wasReady = result.state === "ready";
    result.reason =
      "Last known " + ago(input.onboardingAt, input.now || Date.now()) + ". " + result.reason;
    result.label = result.label + ", last known";
    result.canTest = wasReady;
    result.state = "stale";
    if (result.kind === "ok") result.kind = "warn";
  }
  return result;
}

export function credentialProblem(id: string, input: ReadinessInput): string {
  if (!input.credentialsKnown) return "";
  const found = (input.credentials || []).find((row) => row.id === id);
  if (!found) return "Credential " + id + " is not stored.";
  return found.usable ? "" : "Credential " + id + " is not usable.";
}

export function savedReadiness(input: ReadinessInput): ChannelReadiness {
  const route = input.route || {};
  const transport = input.transport;
  if (input.routeState === "loading") {
    return channel("loading", "", "Loading", "Reading the saved route.");
  }
  if (input.routeState === "unavailable") {
    return channel("unverified", "warn", "Unable to verify", "The saved route could not be read.");
  }
  const ready = (target: string) =>
    channel("ready", "ok", "Configured", "Saved in the route. A test alert verifies delivery.", {
      target,
    });
  const missing = () =>
    channel(
      "not_configured",
      "plain",
      "Not configured",
      "Optional. Nothing is saved for this channel.",
    );
  const broken = (reason: string, target: string) =>
    channel("not_ready", "warn", "Not ready", reason, { target });
  if (transport === "webhook") {
    if (!route.webhookUrl) return missing();
    const match = /^https:\/\/([^/?#@]+)/.exec(route.webhookUrl);
    const host = match ? match[1] : "";
    return host
      ? ready("POST to " + host)
      : broken("The saved webhook URL is not a valid address.", "");
  }
  if (transport === "telegram") {
    if (!route.telegramCredential && !route.telegramChat) return missing();
    if (!route.telegramCredential) return broken("A Telegram credential id is missing.", "");
    const target = "Chat " + (route.telegramChat || "\u2014") + " via " + route.telegramCredential;
    if (!route.telegramChat) return broken("A Telegram chat id is missing.", target);
    const problem = credentialProblem(route.telegramCredential, input);
    return problem ? broken(problem, target) : ready(target);
  }
  const recipients = Array.isArray(route.emailRecipients) ? route.emailRecipients : [];
  if (!route.emailCredential && recipients.length === 0) return missing();
  if (!route.emailCredential) return broken("An email credential id is missing.", "");
  const target =
    countPhrase(recipients.length, "recipient", "recipients") + " via " + route.emailCredential;
  if (recipients.length === 0) return broken("No email recipient is saved.", target);
  const problem = credentialProblem(route.emailCredential, input);
  return problem ? broken(problem, target) : ready(target);
}

/* The readiness of one channel of one project. A reason is given only
     when the evidence names it. An optional channel that is not set up is
     "Not configured", which is not a failure. */
export function channelReadiness(input: ReadinessInput): ChannelReadiness {
  const nostr =
    input.transport === "nostr" || input.transport === "nip17" || input.transport === "marmot";
  let result = nostr ? nostrReadiness(input) : savedReadiness(input);
  if (!nostr && input.routeState === "stale" && result.state === "ready") {
    result = Object.assign(result, {
      state: "stale",
      kind: "warn",
      label: "Configured, last known",
      reason: "The latest catalog read failed. " + result.reason,
    });
  }
  const routed = input.onboarding?.effective?.channels;
  const named =
    input.transport === "telegram" || input.transport === "webhook" || input.transport === "email"
      ? routed?.[input.transport]
      : undefined;
  if (named && named.enabled === false && result.state !== "not_configured") {
    result = Object.assign(result, {
      state: "disabled",
      kind: "plain",
      label: "Disabled",
      reason:
        "This channel is not routed for the project's severities." +
        (named.source ? " Source: " + named.source + "." : "") +
        " " +
        result.reason,
      canTest: false,
    });
  }
  if (input.alertsEnabled === false && (result.state === "ready" || result.state === "stale")) {
    return Object.assign(result, {
      state: "disabled",
      kind: "plain",
      label: "Disabled",
      reason: "Alerts are turned off for this installation. " + result.reason,
      canTest: result.canTest,
    });
  }
  if (
    input.onboarding?.effective?.alertsEnabled === false &&
    (result.state === "ready" || result.state === "stale")
  ) {
    return Object.assign(result, {
      state: "disabled",
      kind: "plain",
      label: "Disabled",
      reason: "Alerts are turned off for this installation. " + result.reason,
      canTest: result.canTest,
    });
  }
  return result;
}

/* ---------------------------------------------------------------- */
/* Transports and feeds                                              */
/* ---------------------------------------------------------------- */

export function transportProjects(payload: TransportPayload | null | undefined) {
  const projects = payload && Array.isArray(payload.projects) ? payload.projects : [];
  const contract = (payload && payload.contract) || "";
  return projects.map((project) => {
    if (Array.isArray(project.latestDeliveries) || contract === "watchdog-transport-evidence-v1") {
      const deliveries = project.latestDeliveries || [];
      return {
        projectId: project.projectId,
        contract: "evidence",
        sampleStatus: "",
        channels: deliveries.map((row) => ({
          name: row.destination || "destination",
          health: row.state === "relay_accepted" ? "historical" : row.state || "unknown",
          reason: "",
          lastMessageAt: null,
          lastPushAt: null,
          lastConfirmedAt: null,
          historicalState: row.state || "",
          messageState: row.messageState || "",
          pushState: row.pushState || "",
          updatedAt: row.updatedAt || 0,
        })),
        emptyHistorical: deliveries.length === 0,
      };
    }
    const transports = project.transports || {};
    const channels = Object.keys(transports).map((name) => {
      const row = transports[name] || {};
      return {
        name: name,
        health: row.health || "unverified",
        reason: row.reason || "",
        lastMessageAt: row.lastAcceptedMessageAt || null,
        lastPushAt: row.lastAcceptedPushAt || null,
        lastConfirmedAt: row.lastConfirmedAt || null,
        historicalState: "",
        messageState: "",
        pushState: "",
        updatedAt: project.observedAt || 0,
      };
    });
    return {
      projectId: project.projectId,
      contract: "health",
      sampleStatus: project.sampleStatus || "unverified",
      channels: channels,
      emptyHistorical: false,
    };
  });
}

export function feedStateLabel(value: string | null | undefined): string {
  if (value === "fresh") return "Current";
  if (value === "cached") return "Cached";
  if (value === "unavailable") return "Unavailable";
  if (value === "stale") return "Stale";
  if (value === "partial") return "Incomplete";
  return value ? String(value).replace(/_/g, " ") : "Unknown";
}

export function healthLabel(value: string | null | undefined): string {
  if (value === "healthy") return "Healthy";
  if (value === "degraded") return "Impaired";
  if (value === "failing") return "Impaired";
  if (value === "disabled") return "Disabled";
  if (value === "unverified") return "Unknown";
  if (value === "historical") return "Historical acceptance";
  if (value === "relay_accepted") return "Accepted by relay";
  return value ? String(value).replace(/_/g, " ") : "Unknown";
}

export function healthReason(value: string | null | undefined): string {
  if (value === "authoritative_delivery") return "Relay acceptance is recorded for this route.";
  if (!value) return "";
  return String(value).replace(/_/g, " ");
}

export function healthKind(value: string | null | undefined): string {
  if (value === "healthy") return "ok";
  if (value === "relay_accepted" || value === "historical") return "info";
  if (value === "failing") return "bad";
  if (value === "degraded" || value === "unverified" || value === "stale") return "warn";
  if (value === "disabled") return "plain";
  return "";
}

/* A heartbeat monitor's freshness from the diagnostics read. */
export function heartbeatState(
  beat: { receivedAt?: number; staleAfterSeconds?: number; idle?: boolean } | null | undefined,
  now: number,
) {
  const row = beat || {};
  const received = row.receivedAt;
  if (typeof received !== "number") return { kind: "", label: "Not received" };
  const window = (row.staleAfterSeconds || 0) * 1000;
  if (window > 0 && now - received > window) return { kind: "warn", label: "Stale" };
  return { kind: "ok", label: row.idle ? "Fresh, idle" : "Fresh" };
}

export { HOUR, DAY, ago, countPhrase, uptimeCoverage } from "./logic.ts";
export { ATTENTION_RANK };
