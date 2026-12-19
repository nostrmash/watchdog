export const operatorKeys = {
  all: (session: string) => ["operator", session] as const,
  overview: (session: string, days: boolean) => ["operator", session, "overview", days] as const,
  incidents: (session: string, status: "open" | "closed") =>
    ["operator", session, "incidents", status] as const,
  failed: (session: string, dismissed: boolean) =>
    ["operator", session, "failed", dismissed] as const,
  deliveries: (session: string) => ["operator", session, "deliveries"] as const,
  catalog: (session: string) => ["operator", session, "catalog"] as const,
  revisions: (session: string) => ["operator", session, "revisions"] as const,
  credentials: (session: string) => ["operator", session, "credentials"] as const,
  installation: (session: string) => ["operator", session, "installation"] as const,
  onboarding: (session: string, projectId: string) =>
    ["operator", session, "onboarding", projectId] as const,
  transports: (session: string) => ["operator", session, "transports"] as const,
  diagnostics: (session: string) => ["operator", session, "diagnostics"] as const,
  history: (session: string, monitorId: string, before?: number) =>
    ["operator", session, "history", monitorId, before ?? null] as const,
  uptime: (session: string, monitorId: string) =>
    ["operator", session, "uptime", monitorId] as const,
};
