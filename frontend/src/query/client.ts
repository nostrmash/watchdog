import { QueryClient } from "@tanstack/react-query";

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 0,
      refetchOnWindowFocus: true,
      refetchOnReconnect: true,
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
