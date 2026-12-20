import { api } from "../api/client";
import { readCatalogLayer } from "../api/contracts";
import {
  catalogSchema,
  credentialsSchema,
  deliveriesSchema,
  diagnosticsSchema,
  failedAlertsSchema,
  historySchema,
  incidentsSchema,
  installationSchema,
  onboardingSchema,
  overviewSchema,
  parseBody,
  revisionsSchema,
  transportsSchema,
  uptimeSchema,
  type CatalogBody,
  type CredentialsBody,
  type DeliveriesBody,
  type DiagnosticsBody,
  type FailedAlertsBody,
  type HistoryBody,
  type IncidentsBody,
  type InstallationBody,
  type OnboardingBody,
  type OverviewBody,
  type RevisionsBody,
  type TransportsBody,
  type UptimeBody,
} from "../api/schemas";

export class OperatorAuthError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string) {
    super(code);
    this.status = status;
    this.code = code;
  }
}

export class OperatorReadError extends Error {
  status: number;
  code: string;
  constructor(status: number, code: string) {
    super(code);
    this.status = status;
    this.code = code;
  }
}

async function readJson(path: string, token: string, signal?: AbortSignal) {
  const result = await api(path, token, { signal });
  if (result.status === 401) throw new OperatorAuthError(401, "unauthorized");
  if (result.status === 503 && result.data.error === "not_configured") {
    throw new OperatorAuthError(503, "not_configured");
  }
  if (!result.ok) {
    throw new OperatorReadError(
      result.status,
      typeof result.data.error === "string" ? result.data.error : "unavailable",
    );
  }
  return result.data;
}

function parseOrThrow<T>(schema: Parameters<typeof parseBody<T>>[0], value: unknown): T {
  const parsed = parseBody(schema, value);
  if (!parsed.ok) throw new OperatorReadError(200, "invalid_response");
  return parsed.data;
}

export async function fetchOverview(
  token: string,
  days: boolean,
  signal?: AbortSignal,
): Promise<OverviewBody> {
  return parseOrThrow(
    overviewSchema,
    await readJson("/v1/monitors" + (days ? "?days=90" : ""), token, signal),
  );
}

export async function fetchIncidents(
  token: string,
  status: "open" | "closed",
  limit: number,
  signal?: AbortSignal,
): Promise<IncidentsBody> {
  return parseOrThrow(
    incidentsSchema,
    await readJson("/v1/incidents?status=" + status + "&limit=" + limit, token, signal),
  );
}

export async function fetchFailed(
  token: string,
  dismissed: boolean,
  signal?: AbortSignal,
): Promise<FailedAlertsBody> {
  return parseOrThrow(
    failedAlertsSchema,
    await readJson("/v1/outbox/failed" + (dismissed ? "?dismissed=true" : ""), token, signal),
  );
}

export async function fetchDeliveries(
  token: string,
  signal?: AbortSignal,
): Promise<DeliveriesBody> {
  return parseOrThrow(deliveriesSchema, await readJson("/v1/outbox/evidence", token, signal));
}

export async function fetchCatalog(token: string, signal?: AbortSignal): Promise<CatalogBody> {
  const body = parseOrThrow<CatalogBody>(
    catalogSchema,
    await readJson("/v1/operator/catalog", token, signal),
  );
  const layer = readCatalogLayer(body.revision, body.document);
  if (layer.kind === "malformed") throw new OperatorReadError(200, "invalid_response");
  return body;
}

export async function fetchRevisions(token: string, signal?: AbortSignal): Promise<RevisionsBody> {
  return parseOrThrow(revisionsSchema, await readJson("/v1/operator/revisions", token, signal));
}

export async function fetchCredentials(
  token: string,
  signal?: AbortSignal,
): Promise<CredentialsBody> {
  return parseOrThrow(credentialsSchema, await readJson("/v1/operator/credentials", token, signal));
}

export async function fetchInstallation(
  token: string,
  signal?: AbortSignal,
): Promise<InstallationBody> {
  return parseOrThrow(installationSchema, await readJson("/v1/operator/settings", token, signal));
}

export async function fetchOnboarding(
  token: string,
  projectId: string,
  signal?: AbortSignal,
): Promise<OnboardingBody> {
  return parseOrThrow(
    onboardingSchema,
    await readJson(
      "/v1/operator/onboarding?project=" + encodeURIComponent(projectId),
      token,
      signal,
    ),
  );
}

export async function fetchTransports(
  token: string,
  signal?: AbortSignal,
): Promise<TransportsBody> {
  return parseOrThrow(transportsSchema, await readJson("/v1/status/transports", token, signal));
}

export async function fetchDiagnostics(
  token: string,
  signal?: AbortSignal,
): Promise<DiagnosticsBody> {
  return parseOrThrow(diagnosticsSchema, await readJson("/v1/diagnostics/monitors", token, signal));
}

export async function fetchHistory(
  token: string,
  monitorId: string,
  before: number | undefined,
  signal?: AbortSignal,
): Promise<HistoryBody> {
  const path =
    "/v1/monitors/" +
    encodeURIComponent(monitorId) +
    "/history?limit=20" +
    (before ? "&before=" + before : "");
  return parseOrThrow(historySchema, await readJson(path, token, signal));
}

export async function fetchUptime(
  token: string,
  monitorId: string,
  signal?: AbortSignal,
): Promise<UptimeBody> {
  return parseOrThrow(
    uptimeSchema,
    await readJson("/v1/monitors/" + encodeURIComponent(monitorId) + "/uptime", token, signal),
  );
}
