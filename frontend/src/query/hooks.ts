import { useQueries, useQuery } from "@tanstack/react-query";
import { currentSession, currentState } from "../console/operator";
import { catalogLayer, overview } from "./server";
import {
  fetchCatalog,
  fetchCredentials,
  fetchDeliveries,
  fetchDiagnostics,
  fetchFailed,
  fetchHistory,
  fetchIncidents,
  fetchInstallation,
  fetchOnboarding,
  fetchOverview,
  fetchRevisions,
  fetchTransports,
  fetchUptime,
} from "./fetchers";
import { operatorKeys } from "./keys";

function sessionAuth() {
  const session = currentSession();
  const token = currentState().token;
  const operator = currentState().operator;
  return {
    session,
    token,
    operator,
    enabled: Boolean(token) && session !== "anonymous",
  };
}

/* Overview is observed here so the shell can subscribe to the same
   session-scoped cache that refresh() fills. */
export function useOverviewQuery(days: boolean) {
  const { session, token, enabled } = sessionAuth();
  return useQuery({
    queryKey: operatorKeys.overview(session, days),
    queryFn: ({ signal }) => fetchOverview(token, days, signal),
    enabled,
    staleTime: 15_000,
  });
}

export function useOperatorServer() {
  const { session, token, operator, enabled } = sessionAuth();
  const tab = currentState().tab;
  const settings = enabled && operator && (tab === "settings" || currentState().manage.dirty);
  const system = enabled && operator && tab === "system";
  const expanded = Object.keys(currentState().expanded);
  const projects =
    settings && currentState().settingsSection === "alerts"
      ? (catalogLayer()?.projects || overview()?.projects || []).map((project) => project.id)
      : [];

  useQueries({
    queries: [
      {
        queryKey: operatorKeys.overview(session, false),
        queryFn: ({ signal }) => fetchOverview(token, false, signal),
        enabled,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.overview(session, true),
        queryFn: ({ signal }) => fetchOverview(token, true, signal),
        enabled,
        staleTime: 10 * 60_000,
      },
      {
        queryKey: operatorKeys.incidents(session, "open"),
        queryFn: ({ signal }) => fetchIncidents(token, "open", 100, signal),
        enabled: enabled && operator,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.incidents(session, "closed"),
        queryFn: ({ signal }) => fetchIncidents(token, "closed", 100, signal),
        enabled: enabled && operator,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.failed(session, false),
        queryFn: ({ signal }) => fetchFailed(token, false, signal),
        enabled: enabled && operator,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.failed(session, true),
        queryFn: ({ signal }) => fetchFailed(token, true, signal),
        enabled: enabled && operator,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.deliveries(session),
        queryFn: ({ signal }) => fetchDeliveries(token, signal),
        enabled: enabled && operator,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.catalog(session),
        queryFn: ({ signal }) => fetchCatalog(token, signal),
        enabled: settings,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.revisions(session),
        queryFn: ({ signal }) => fetchRevisions(token, signal),
        enabled: settings,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.credentials(session),
        queryFn: ({ signal }) => fetchCredentials(token, signal),
        enabled: settings,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.installation(session),
        queryFn: ({ signal }) => fetchInstallation(token, signal),
        enabled: settings,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.transports(session),
        queryFn: ({ signal }) => fetchTransports(token, signal),
        enabled: system,
        staleTime: 15_000,
      },
      {
        queryKey: operatorKeys.diagnostics(session),
        queryFn: ({ signal }) => fetchDiagnostics(token, signal),
        enabled: system,
        staleTime: 15_000,
      },
      ...projects.map((projectId) => ({
        queryKey: operatorKeys.onboarding(session, projectId),
        queryFn: ({ signal }: { signal: AbortSignal }) => fetchOnboarding(token, projectId, signal),
        enabled: settings,
        staleTime: 15_000,
      })),
      ...expanded.flatMap((monitorId) => [
        {
          queryKey: operatorKeys.uptime(session, monitorId),
          queryFn: ({ signal }: { signal: AbortSignal }) => fetchUptime(token, monitorId, signal),
          enabled,
          staleTime: 15_000,
        },
        {
          queryKey: operatorKeys.history(session, monitorId),
          queryFn: ({ signal }: { signal: AbortSignal }) =>
            fetchHistory(token, monitorId, undefined, signal),
          enabled,
          staleTime: 15_000,
        },
      ]),
    ],
  });
}
