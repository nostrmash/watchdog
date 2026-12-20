import { useQuery } from "@tanstack/react-query";
import { currentSession, currentState } from "../console/operator";
import { fetchOverview } from "./fetchers";
import { operatorKeys } from "./keys";

/* Overview is observed here so the shell can subscribe to the same
   session-scoped cache that refresh() fills. Other section reads still
   project through the session snapshot until those views are migrated. */
export function useOverviewQuery(days: boolean) {
  const session = currentSession();
  const token = currentState().token;
  return useQuery({
    queryKey: operatorKeys.overview(session, days),
    queryFn: ({ signal }) => fetchOverview(token, days, signal),
    enabled: Boolean(token) && session !== "anonymous",
    staleTime: 15_000,
  });
}
