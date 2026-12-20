import { z } from "zod";

/* Zod's default probe uses Function(), which a strict CSP reports even when
   the throw is caught. Jitless keeps validation inside the policy. */
z.config({ jitless: true });

const id = z.string().min(1);
const timestamp = z.number().finite();
const optionalTimestamp = timestamp.nullable().optional();

export const projectSchema = z.object({
  id,
  name: z.string().optional(),
  alerts: z.record(z.string(), z.unknown()).optional(),
});

export const monitorSchema = z.object({
  id,
  name: z.string().optional(),
  projectId: z.string().optional(),
  kind: z.string().optional(),
  severity: z.string().optional(),
  intervalSeconds: z.number().finite().optional(),
  enabled: z.boolean(),
  public: z.boolean().optional(),
  status: z.string().min(1),
  maintenance: z.unknown().optional(),
  stale: z.boolean().optional(),
  lastCheckAt: optionalTimestamp,
  lastSuccessAt: optionalTimestamp,
  latencyMs: z.number().finite().nullable().optional(),
  consecutiveFailures: z.number().finite().optional(),
  errorClass: z.string().nullable().optional(),
  security: z.unknown().nullable().optional(),
  uptime: z.record(z.string(), z.number().finite().nullable()).optional(),
  dailyUptime: z.array(z.number().finite().nullable()).optional(),
  heartbeat: z
    .object({
      receivedAt: optionalTimestamp,
      progressChangedAt: optionalTimestamp,
    })
    .nullable()
    .optional(),
});

export const overviewSchema = z.object({
  generatedAt: timestamp,
  operator: z.boolean(),
  monitoringEnabled: z.boolean(),
  alertsEnabled: z.boolean(),
  recording: z.boolean(),
  scheduler: z
    .object({
      state: z.string().optional(),
      successAt: optionalTimestamp,
      catalogRevision: z.number().finite().nullable().optional(),
      headRevision: z.number().finite().nullable().optional(),
      error: z.string().nullable().optional(),
    })
    .optional(),
  projects: z.array(projectSchema),
  monitors: z.array(monitorSchema),
  maintenanceWindows: z.array(z.unknown()).optional(),
  firstDay: timestamp.optional(),
});

export const incidentSchema = z.object({
  id,
  monitorId: z.string().optional(),
  projectId: z.string().optional(),
  status: z.string().optional(),
  kind: z.string().optional(),
  severity: z.string().optional(),
  openedAt: optionalTimestamp,
  closedAt: optionalTimestamp,
  durationMs: z.number().finite().nullable().optional(),
  openReason: z.string().nullable().optional(),
  closeReason: z.string().nullable().optional(),
  reminderCount: z.number().finite().optional(),
  ackedAt: optionalTimestamp,
  silencedUntil: optionalTimestamp,
  errorClass: z.string().nullable().optional(),
});

export const incidentsSchema = z.object({
  incidents: z.array(incidentSchema),
  limit: z.number().finite().optional(),
  truncated: z.boolean(),
});

export const failedAlertSchema = z.object({
  id,
  monitorId: z.string().optional(),
  destination: z.string().optional(),
  updatedAt: optionalTimestamp,
  attemptCount: z.number().finite().optional(),
  incidentId: z.string().nullable().optional(),
  dismissedAt: optionalTimestamp,
  lastError: z.string().nullable().optional(),
  transportFailure: z.unknown().optional(),
});

export const failedAlertsSchema = z.object({
  alerts: z.array(failedAlertSchema),
  active: z.number().finite(),
  dismissed: z.number().finite(),
});

export const deliverySchema = z.object({
  id,
  incidentId: z.string().nullable().optional(),
  monitorId: z.string().optional(),
  destination: z.string().optional(),
  state: z.string().optional(),
  messageState: z.string().nullable().optional(),
  pushState: z.string().nullable().optional(),
  updatedAt: optionalTimestamp,
  dismissedAt: optionalTimestamp,
  words: z.array(z.string()).optional(),
});

export const deliveriesSchema = z.object({
  deliveries: z.array(deliverySchema),
});

export const historySchema = z.object({
  monitorId: id,
  recording: z.boolean().optional(),
  checks: z.array(
    z.object({
      at: timestamp,
      status: z.string().optional(),
      latencyMs: z.number().finite().nullable().optional(),
      errorClass: z.string().nullable().optional(),
    }),
  ),
  nextBefore: timestamp.nullable().optional(),
});

export const uptimeSchema = z.object({
  monitorId: id,
  recording: z.boolean().optional(),
  windows: z.record(z.string(), z.unknown()),
  days: z.array(z.unknown()),
});

export const channelSchema = z.object({
  enabled: z.boolean(),
  required: z.boolean(),
  source: z.string().min(1),
});

export const effectiveRouteSchema = z.object({
  recipient: z.object({
    configured: z.boolean(),
    source: z.string().min(1),
    editable: z.boolean().optional(),
    fingerprint: z.string().optional(),
  }),
  sender: z.object({
    configured: z.boolean(),
    source: z.string().min(1),
  }),
  channels: z.object({
    marmot: channelSchema,
    nip17: channelSchema,
    telegram: channelSchema,
    webhook: channelSchema,
    email: channelSchema,
  }),
  alertsEnabled: z.boolean(),
  nip17Enabled: z.boolean(),
  marmotEnabled: z.boolean(),
});

export const onboardingSchema = z
  .object({
    project: z.boolean().optional(),
    sender: z.unknown().optional(),
    recipient: z.unknown().optional(),
    conversation: z.string().optional(),
    conversationAuthority: z.string().optional(),
    join: z.string().optional(),
    recipientKey: z.string().optional(),
    recipientTokenReady: z.boolean().optional(),
    effective: effectiveRouteSchema,
  })
  .passthrough();

export const catalogSchema = z.object({
  revision: z.number().finite().nullable().optional(),
  document: z.string().nullable().optional(),
});

export const catalogDocumentSchema = z
  .object({
    projects: z.array(z.object({ id }).passthrough()),
    monitors: z.array(z.object({ id }).passthrough()),
    routes: z.record(z.string(), z.unknown()).optional(),
    paused: z.array(z.string()).optional(),
    removedMonitors: z
      .array(z.union([z.string(), z.object({ id: z.string().optional() }).passthrough()]))
      .optional(),
  })
  .passthrough();

export const revisionsSchema = z.object({
  active: z.number().finite().nullable().optional(),
  revisions: z.array(
    z.object({
      id: z.number().finite(),
      hash: z.string().optional(),
      author: z.string().optional(),
      at: timestamp.optional(),
    }),
  ),
});

export const credentialsSchema = z.object({
  credentials: z.array(
    z.object({
      id,
      usable: z.boolean().optional(),
      kind: z.string().optional(),
      fingerprint: z.string().optional(),
      projectId: z.string().optional(),
      purpose: z.string().optional(),
      publicKey: z.string().optional(),
    }),
  ),
});

export const installationSchema = z.object({
  checks: z.object({
    environment: z.boolean(),
    page: z.boolean(),
    effective: z.boolean(),
  }),
  alerts: z.object({
    environment: z.boolean(),
    page: z.boolean(),
    effective: z.boolean(),
  }),
  hosted: z.boolean().optional(),
  runtime: z.string().min(1),
  version: z.string().optional(),
  retention: z
    .object({
      failedAlertDays: z.number().finite().optional(),
      closedIncidentDays: z.number().finite().optional(),
    })
    .optional(),
  settings: z.array(
    z.object({
      name: z.string().min(1),
      value: z.string(),
      source: z.string().min(1),
    }),
  ),
});

export const transportsSchema = z.object({
  contract: z.string().min(1),
  projects: z.array(
    z
      .object({
        projectId: id,
        sampleStatus: z.string().optional(),
        latestDeliveries: z.array(z.unknown()).optional(),
        transports: z.record(z.string(), z.unknown()).optional(),
      })
      .passthrough(),
  ),
});

export const diagnosticsSchema = z.object({
  monitors: z.array(
    z.object({
      id,
      projectId: z.string().optional(),
      enabled: z.boolean(),
      status: z.string().min(1),
      lastCheckedAt: optionalTimestamp,
      errorCode: z.string().nullable().optional(),
      heartbeat: z.unknown().nullable().optional(),
    }),
  ),
});

export type OverviewBody = z.infer<typeof overviewSchema>;
export type IncidentsBody = z.infer<typeof incidentsSchema>;
export type FailedAlertsBody = z.infer<typeof failedAlertsSchema>;
export type DeliveriesBody = z.infer<typeof deliveriesSchema>;
export type HistoryBody = z.infer<typeof historySchema>;
export type UptimeBody = z.infer<typeof uptimeSchema>;
export type OnboardingBody = z.infer<typeof onboardingSchema>;
export type CatalogBody = z.infer<typeof catalogSchema>;
export type CatalogDocument = z.infer<typeof catalogDocumentSchema>;
export type RevisionsBody = z.infer<typeof revisionsSchema>;
export type CredentialsBody = z.infer<typeof credentialsSchema>;
export type InstallationBody = z.infer<typeof installationSchema>;
export type TransportsBody = z.infer<typeof transportsSchema>;
export type DiagnosticsBody = z.infer<typeof diagnosticsSchema>;
export type EffectiveRoute = z.infer<typeof effectiveRouteSchema>;

export type ParseResult<T> = { ok: true; data: T } | { ok: false; error: string };

export function parseBody<T>(schema: z.ZodType<T>, value: unknown): ParseResult<T> {
  const parsed = schema.safeParse(value);
  if (parsed.success) return { ok: true, data: parsed.data };
  return { ok: false, error: "invalid_response" };
}
