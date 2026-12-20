import * as L from "../model/model";
import { readCatalogLayer } from "../api/contracts";
import type {
  CatalogBody,
  CredentialsBody,
  DeliveriesBody,
  DiagnosticsBody,
  FailedAlertsBody,
  HistoryBody,
  IncidentsBody,
  InstallationBody,
  OnboardingBody,
  OverviewBody,
  RevisionsBody,
  TransportsBody,
  UptimeBody,
} from "../api/schemas";
import { currentSession, currentState } from "../console/operator";
import type {
  CatalogLayer,
  Delivery,
  EvidenceMap,
  FailedAlert,
  Incident,
  MonitorDetail,
  Overview,
} from "../console/types";
import type { Evidence } from "../model/types";
import { queryClient } from "./client";
import { operatorKeys } from "./keys";

function sessionKey() {
  return currentSession();
}

function cached<T>(key: readonly unknown[]): T | undefined {
  return queryClient.getQueryData<T>(key);
}

export function queryEvidence(key: readonly unknown[]): Evidence {
  const query = queryClient.getQueryState(key);
  if (!query || (query.dataUpdatedAt === 0 && query.status === "pending" && !query.error)) {
    return L.emptyEvidence();
  }
  if (query.data !== undefined && query.status !== "error") {
    return {
      tried: true,
      ok: true,
      stale: false,
      failed: false,
      observedAt: query.dataUpdatedAt,
      error: "",
    };
  }
  if (query.data !== undefined) {
    return {
      tried: true,
      ok: true,
      stale: true,
      failed: true,
      observedAt: query.dataUpdatedAt,
      error: query.error instanceof Error ? query.error.message : "unavailable",
    };
  }
  if (query.status === "error" || query.error) {
    return {
      tried: true,
      ok: false,
      stale: false,
      failed: true,
      observedAt: 0,
      error: query.error instanceof Error ? query.error.message : "unavailable",
    };
  }
  return L.emptyEvidence();
}

function newerEvidence(left: Evidence, right: Evidence): Evidence {
  if (!left.tried) return right;
  if (!right.tried) return left;
  return right.observedAt >= left.observedAt ? right : left;
}

export function overview(): Overview | null {
  const session = sessionKey();
  const daily = cached<OverviewBody>(operatorKeys.overview(session, true));
  const plain = cached<OverviewBody>(operatorKeys.overview(session, false));
  if (!plain && !daily) return null;
  if (!plain) return daily as Overview;
  if (!daily) return plain as Overview;
  const dailyById = new Map((daily.monitors || []).map((monitor) => [monitor.id, monitor]));
  return {
    ...(plain as Overview),
    firstDay: daily.firstDay ?? plain.firstDay,
    monitors: (plain.monitors || []).map((monitor) => {
      const held = dailyById.get(monitor.id);
      if (!held) return monitor as Overview["monitors"][number];
      return {
        ...(monitor as Overview["monitors"][number]),
        uptime: held.uptime ?? monitor.uptime,
        dailyUptime: held.dailyUptime ?? monitor.dailyUptime,
      };
    }),
  };
}

export function openIncidents(): Incident[] {
  return (cached<IncidentsBody>(operatorKeys.incidents(sessionKey(), "open"))?.incidents ||
    []) as Incident[];
}

export function closedIncidents(): Incident[] {
  return (cached<IncidentsBody>(operatorKeys.incidents(sessionKey(), "closed"))?.incidents ||
    []) as Incident[];
}

export function openTruncated(): boolean {
  return Boolean(cached<IncidentsBody>(operatorKeys.incidents(sessionKey(), "open"))?.truncated);
}

export function closedTruncated(): boolean {
  return Boolean(cached<IncidentsBody>(operatorKeys.incidents(sessionKey(), "closed"))?.truncated);
}

export function failed(): FailedAlert[] {
  return (cached<FailedAlertsBody>(operatorKeys.failed(sessionKey(), false))?.alerts ||
    []) as FailedAlert[];
}

export function dismissed(): FailedAlert[] {
  return (cached<FailedAlertsBody>(operatorKeys.failed(sessionKey(), true))?.alerts ||
    []) as FailedAlert[];
}

export function failedCounts(): { active: number; dismissed: number } {
  const body = cached<FailedAlertsBody>(operatorKeys.failed(sessionKey(), false));
  return { active: body?.active || 0, dismissed: body?.dismissed || 0 };
}

export function deliveries(): Delivery[] {
  return (cached<DeliveriesBody>(operatorKeys.deliveries(sessionKey()))?.deliveries ||
    []) as Delivery[];
}

export function catalog(): CatalogBody | undefined {
  return cached<CatalogBody>(operatorKeys.catalog(sessionKey()));
}

export function manageLayer(): CatalogLayer | null {
  const ui = currentState();
  const holding = ui.manage.dirty || ui.settingsFormOpen || Boolean(ui.manage.editingRoute);
  if (holding && ui.manage.layer) return ui.manage.layer;
  return catalogLayer() || ui.manage.layer;
}

let parsedCatalog: {
  session: string;
  revision: number | null;
  document: string | null;
  layer: CatalogLayer | null;
} | null = null;

export function catalogLayer(): CatalogLayer | null {
  const session = sessionKey();
  const body = catalog();
  if (!body) return null;
  if (
    parsedCatalog &&
    parsedCatalog.session === session &&
    parsedCatalog.revision === body.revision &&
    parsedCatalog.document === body.document
  ) {
    return parsedCatalog.layer;
  }
  const layer = readCatalogLayer(body.revision, body.document);
  const parsed = layer.kind === "present" ? (layer.document as CatalogLayer) : null;
  parsedCatalog = {
    session,
    revision: body.revision,
    document: body.document,
    layer: parsed,
  };
  return parsed;
}

export function catalogRevision(): number | null {
  const body = catalog();
  return body && typeof body.revision === "number" ? body.revision : null;
}

export function revisions(): RevisionsBody["revisions"] {
  return cached<RevisionsBody>(operatorKeys.revisions(sessionKey()))?.revisions || [];
}

export function credentials(): CredentialsBody["credentials"] {
  return cached<CredentialsBody>(operatorKeys.credentials(sessionKey()))?.credentials || [];
}

export function installation(): InstallationBody | null {
  return cached<InstallationBody>(operatorKeys.installation(sessionKey())) || null;
}

export function transports(): TransportsBody | null {
  return cached<TransportsBody>(operatorKeys.transports(sessionKey())) || null;
}

export function diagnostics(): DiagnosticsBody | null {
  return cached<DiagnosticsBody>(operatorKeys.diagnostics(sessionKey())) || null;
}

export function onboarding(projectId: string): OnboardingBody | null {
  return cached<OnboardingBody>(operatorKeys.onboarding(sessionKey(), projectId)) || null;
}

export function readiness(projectId: string) {
  return {
    evidence: queryEvidence(operatorKeys.onboarding(sessionKey(), projectId)),
    data: onboarding(projectId),
  };
}

export function daily(monitorId: string) {
  const current = overview();
  const monitor = current?.monitors.find((row) => row.id === monitorId);
  return { uptime: monitor?.uptime, days: monitor?.dailyUptime };
}

export function firstDay(): number {
  return overview()?.firstDay || 0;
}

export function detail(monitorId: string): MonitorDetail {
  const session = sessionKey();
  const ui = currentState().detail[monitorId] || {};
  const uptime = cached<UptimeBody>(operatorKeys.uptime(session, monitorId));
  const first = cached<HistoryBody>(operatorKeys.history(session, monitorId));
  if (!uptime && !first) {
    if (ui.error) return { error: ui.error };
    return { loading: ui.loading !== false };
  }
  const checks = [...(first?.checks || [])];
  let nextBefore = typeof first?.nextBefore === "number" ? first.nextBefore : null;
  for (const before of ui.pages || []) {
    const page = cached<HistoryBody>(operatorKeys.history(session, monitorId, before));
    if (!page) break;
    checks.push(...(page.checks || []));
    nextBefore = typeof page.nextBefore === "number" ? page.nextBefore : null;
  }
  const historyState = queryClient.getQueryState(operatorKeys.history(session, monitorId));
  const uptimeState = queryClient.getQueryState(operatorKeys.uptime(session, monitorId));
  const failed = historyState?.status === "error" || uptimeState?.status === "error";
  return {
    windows: uptime?.windows as MonitorDetail["windows"],
    days: uptime?.days as MonitorDetail["days"],
    checks,
    nextBefore,
    pages: ui.pages,
    loadedAt: historyState?.dataUpdatedAt || uptimeState?.dataUpdatedAt,
    stale: Boolean(failed && (uptime || first)),
    error: !uptime && !first && failed ? "The history could not be loaded." : undefined,
  };
}

export function credentialsHeld(): boolean {
  return queryEvidence(operatorKeys.credentials(sessionKey())).ok;
}

function catalogEvidence(session: string): Evidence {
  const held = queryEvidence(operatorKeys.catalog(session));
  const body = cached<CatalogBody>(operatorKeys.catalog(session));
  if (body && held.ok) {
    const layer = readCatalogLayer(body.revision, body.document);
    if (layer.kind === "malformed") {
      return {
        tried: true,
        ok: false,
        stale: false,
        failed: true,
        observedAt: held.observedAt,
        error: "invalid_response",
      };
    }
  }
  return held;
}

export function evidence(): EvidenceMap {
  const session = sessionKey();
  return {
    overview: newerEvidence(
      queryEvidence(operatorKeys.overview(session, true)),
      queryEvidence(operatorKeys.overview(session, false)),
    ),
    incidents: queryEvidence(operatorKeys.incidents(session, "open")),
    closed: queryEvidence(operatorKeys.incidents(session, "closed")),
    failed: queryEvidence(operatorKeys.failed(session, false)),
    dismissed: queryEvidence(operatorKeys.failed(session, true)),
    deliveries: queryEvidence(operatorKeys.deliveries(session)),
    catalog: catalogEvidence(session),
    transports: queryEvidence(operatorKeys.transports(session)),
    diagnostics: queryEvidence(operatorKeys.diagnostics(session)),
    installation: queryEvidence(operatorKeys.installation(session)),
  };
}

export function seedOperatorCache(partial: {
  overview?: Overview;
  openIncidents?: Incident[];
  closedIncidents?: Incident[];
  failed?: FailedAlert[];
  dismissed?: FailedAlert[];
  failedCounts?: { active: number; dismissed: number };
  deliveries?: Delivery[];
}) {
  const session = sessionKey();
  if (partial.overview) {
    queryClient.setQueryData(operatorKeys.overview(session, true), partial.overview);
    queryClient.setQueryData(operatorKeys.overview(session, false), partial.overview);
  }
  if (partial.openIncidents) {
    queryClient.setQueryData(operatorKeys.incidents(session, "open"), {
      incidents: partial.openIncidents,
      truncated: false,
    });
  }
  if (partial.closedIncidents) {
    queryClient.setQueryData(operatorKeys.incidents(session, "closed"), {
      incidents: partial.closedIncidents,
      truncated: false,
    });
  }
  if (partial.failed || partial.failedCounts) {
    queryClient.setQueryData(operatorKeys.failed(session, false), {
      alerts: partial.failed || [],
      active: partial.failedCounts?.active ?? (partial.failed || []).length,
      dismissed: partial.failedCounts?.dismissed ?? 0,
    });
  }
  if (partial.dismissed) {
    queryClient.setQueryData(operatorKeys.failed(session, true), {
      alerts: partial.dismissed,
      active: partial.failedCounts?.active ?? 0,
      dismissed: partial.failedCounts?.dismissed ?? partial.dismissed.length,
    });
  }
  if (partial.deliveries) {
    queryClient.setQueryData(operatorKeys.deliveries(session), {
      deliveries: partial.deliveries,
    });
  }
}
