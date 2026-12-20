import { QueryClient } from "@tanstack/react-query";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 0,
      /* Polling, manual refresh, visibility and reconnect are owned by
         refresh(). Observer refetch on those events would double every
         ordinary cycle. */
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      staleTime: 15_000,
      gcTime: 5 * 60_000,
    },
    mutations: {
      retry: 0,
    },
  },
});

export function resetOperatorQueries(): void {
  void queryClient.cancelQueries();
  queryClient.clear();
}
