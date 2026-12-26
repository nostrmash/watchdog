import { z } from "zod";

/* Zod's default probe uses Function(), which a strict CSP reports even when
   the throw is caught. Jitless keeps validation inside the policy. */
z.config({ jitless: true });

const id = z.string().min(1);
const timestamp = z.number().finite().nonnegative();
const optionalTimestamp = timestamp.nullable().optional();
const count = z.number().finite().int().nonnegative();
const optionalCount = count.optional();

function uniqueIds<T extends { id: string }>(rows: T[], ctx: z.RefinementCtx, label: string) {
  const seen = new Set<string>();
  for (const [index, row] of rows.entries()) {
    if (seen.has(row.id)) {
      ctx.addIssue({
        code: "custom",
        message: "duplicate " + label,
        path: [index, "id"],
      });
    }
    seen.add(row.id);
  }
}

export const MONITOR_STATUSES = [
  "healthy",
  "degraded",
  "down",
  "misconfigured",
  "unknown",
  "disabled",
] as const;

export const DELIVERY_STATES = ["queued", "relay_accepted", "retrying", "failed"] as const;

export const SCHEDULER_STATES = ["fresh", "stale", "idle", "uninitialized"] as const;

export const COVERAGE_STATES = [
  "complete",
  "partial",
  "unavailable",
  "incomplete",
  "policy_only",
] as const;

export const FEED_STATES = ["fresh", "cached", "stale", "unavailable"] as const;

export const INCIDENT_STATUSES = ["open", "closed"] as const;

export const securitySchema = z
  .object({
    coverage: z.enum(COVERAGE_STATES).optional(),
    errorCode: z.string().nullable().optional(),
    vendor: z.string().optional(),
    attemptedAt: optionalTimestamp,
    succeededAt: optionalTimestamp,
    advisoriesCheckedAt: optionalTimestamp,
    releasesCheckedAt: optionalTimestamp,
    advisoriesStale: z.boolean().optional(),
    releasesStale: z.boolean().optional(),
    advisoriesState: z.enum(FEED_STATES).optional(),
    releasesState: z.enum(FEED_STATES).optional(),
    consecutiveFailures: optionalCount,
  })
  .passthrough()
  .superRefine((value, ctx) => {
    if (value.coverage === "complete" && (value.advisoriesStale || value.releasesStale)) {
      ctx.addIssue({
        code: "custom",
        message: "complete coverage cannot also be stale",
      });
    }
  });

export const projectSchema = z
  .object({
    id,
    name: z.string().optional(),
    alerts: z.record(z.string(), z.unknown()).optional(),
  })
  .passthrough();

const monitorVersionSchema = z.object({
  installed: z.string().nullable(),
  latest: z.string().nullable(),
  releaseUrl: z.url({ protocol: /^https$/, hostname: /^(www\.)?github\.com$/ }).nullable(),
  releaseStale: z.boolean(),
  updateAvailable: z.boolean().nullable(),
});

export type MonitorVersion = z.infer<typeof monitorVersionSchema>;

export const monitorSchema = z
  .object({
    id,
    name: z.string().optional(),
    projectId: z.string().optional(),
    kind: z.string().optional(),
    severity: z.string().optional(),
    intervalSeconds: z.number().finite().positive().optional(),
    enabled: z.boolean(),
    public: z.boolean().optional(),
    status: z.enum(MONITOR_STATUSES),
    maintenance: z
      .object({
        id: z.string().optional(),
        monitorId: z.string().optional(),
        until: optionalTimestamp,
        reason: z.string().optional(),
        active: z.boolean().optional(),
        startsAt: optionalTimestamp,
        endsAt: optionalTimestamp,
        note: z.string().nullable().optional(),
      })
      .passthrough()
      .nullable()
      .optional(),
    stale: z.boolean().optional(),
    lastCheckAt: optionalTimestamp,
    lastSuccessAt: optionalTimestamp,
    latencyMs: z.number().finite().nonnegative().nullable().optional(),
    consecutiveFailures: optionalCount,
    errorClass: z.string().nullable().optional(),
    security: securitySchema.nullable().optional(),
    version: monitorVersionSchema.optional(),
    uptime: z.record(z.string(), z.number().finite().min(0).max(1).nullable()).optional(),
    dailyUptime: z.array(z.number().finite().min(0).max(1).nullable()).optional(),
    heartbeat: z
      .object({
        receivedAt: optionalTimestamp,
        progressChangedAt: optionalTimestamp,
      })
      .passthrough()
      .nullable()
      .optional(),
  })
  .passthrough();

export const overviewSchema = z
  .object({
    generatedAt: timestamp,
    operator: z.boolean(),
    monitoringEnabled: z.boolean(),
    alertsEnabled: z.boolean(),
    recording: z.boolean(),
    scheduler: z
      .object({
        state: z.enum(SCHEDULER_STATES).optional(),
        successAt: optionalTimestamp,
        catalogRevision: z.number().finite().int().nonnegative().nullable().optional(),
        headRevision: z.number().finite().int().nonnegative().nullable().optional(),
        error: z.string().nullable().optional(),
      })
      .passthrough()
      .optional(),
    projects: z.array(projectSchema).superRefine((rows, ctx) => uniqueIds(rows, ctx, "project id")),
    monitors: z.array(monitorSchema).superRefine((rows, ctx) => uniqueIds(rows, ctx, "monitor id")),
    maintenanceWindows: z
      .array(
        z
          .object({
            id: z.string().optional(),
            monitorId: z.string().optional(),
            until: optionalTimestamp,
            reason: z.string().optional(),
            active: z.boolean().optional(),
            startsAt: optionalTimestamp,
            endsAt: optionalTimestamp,
            note: z.string().nullable().optional(),
          })
          .passthrough(),
      )
      .optional(),
    firstDay: timestamp.optional(),
  })
  .passthrough();

export const incidentSchema = z
  .object({
    id,
    monitorId: z.string().optional(),
    projectId: z.string().optional(),
    status: z.enum(INCIDENT_STATUSES).optional(),
    kind: z.string().optional(),
    severity: z.string().optional(),
    openedAt: optionalTimestamp,
    closedAt: optionalTimestamp,
    durationMs: z.number().finite().nonnegative().nullable().optional(),
    openReason: z.string().nullable().optional(),
    closeReason: z.string().nullable().optional(),
    reminderCount: optionalCount,
    ackedAt: optionalTimestamp,
    silencedUntil: optionalTimestamp,
    errorClass: z.string().nullable().optional(),
  })
  .passthrough();

export const incidentsSchema = z
  .object({
    incidents: z
      .array(incidentSchema)
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "incident id")),
    limit: optionalCount,
    truncated: z.boolean(),
  })
  .passthrough();

export const failedAlertSchema = z
  .object({
    id,
    monitorId: z.string().optional(),
    destination: z.string().optional(),
    updatedAt: optionalTimestamp,
    attemptCount: optionalCount,
    incidentId: z.string().nullable().optional(),
    dismissedAt: optionalTimestamp,
    lastError: z.string().nullable().optional(),
    transportFailure: z.unknown().optional(),
  })
  .passthrough();

export const failedAlertsSchema = z
  .object({
    alerts: z.array(failedAlertSchema).superRefine((rows, ctx) => uniqueIds(rows, ctx, "alert id")),
    active: count,
    dismissed: count,
  })
  .passthrough();

export const deliverySchema = z
  .object({
    id,
    incidentId: z.string().nullable().optional(),
    monitorId: z.string().optional(),
    destination: z.string().optional(),
    state: z.string().min(1),
    messageState: z.string().nullable().optional(),
    pushState: z.string().nullable().optional(),
    updatedAt: optionalTimestamp,
    dismissedAt: optionalTimestamp,
    words: z.array(z.string()).optional(),
  })
  .passthrough();

export const deliveriesSchema = z
  .object({
    deliveries: z
      .array(deliverySchema)
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "delivery id")),
    limit: optionalCount,
  })
  .passthrough();

export const historySchema = z
  .object({
    monitorId: id,
    recording: z.boolean().optional(),
    checks: z.array(
      z
        .object({
          at: timestamp,
          status: z.string().optional(),
          latencyMs: z.number().finite().nonnegative().nullable().optional(),
          errorClass: z.string().nullable().optional(),
        })
        .passthrough(),
    ),
    nextBefore: timestamp.nullable().optional(),
  })
  .passthrough();

const uptimeRatio = z.number().finite().min(0).max(1).nullable();
const latencyMs = z.number().finite().nonnegative().nullable();

export const uptimeWindowSchema = z
  .object({
    checks: count,
    healthy: optionalCount,
    degraded: optionalCount,
    down: optionalCount,
    inconclusive: optionalCount,
    uptime: uptimeRatio,
    averageLatencyMs: latencyMs.optional(),
    maxLatencyMs: latencyMs.optional(),
    date: z.string().min(1).optional(),
    dayStart: timestamp.optional(),
  })
  .passthrough();

export const uptimeSchema = z
  .object({
    monitorId: id,
    recording: z.boolean().optional(),
    windows: z.record(z.string(), uptimeWindowSchema),
    days: z.array(uptimeWindowSchema),
  })
  .passthrough();

export const channelSchema = z
  .object({
    enabled: z.boolean(),
    required: z.boolean(),
    source: z.string().min(1),
  })
  .passthrough();

export const effectiveRouteSchema = z
  .object({
    recipient: z
      .object({
        configured: z.boolean(),
        source: z.string().min(1),
        editable: z.boolean().optional(),
        fingerprint: z.string().optional(),
      })
      .passthrough(),
    sender: z
      .object({
        configured: z.boolean(),
        source: z.string().min(1),
      })
      .passthrough(),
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
  })
  .passthrough();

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

export const catalogSchema = z
  .object({
    revision: z.number().finite().int().nonnegative().nullable(),
    document: z.string().nullable(),
  })
  .passthrough()
  .superRefine((value, ctx) => {
    const absent = value.revision === null && value.document === null;
    const present =
      typeof value.revision === "number" &&
      typeof value.document === "string" &&
      value.document.length > 0;
    if (!absent && !present) {
      ctx.addIssue({
        code: "custom",
        message: "catalog envelope is incomplete",
      });
    }
  });

const catalogProjectSchema = z
  .object({
    id,
    name: z.string().min(1),
    senderCredential: z.string().optional(),
  })
  .strict();

const catalogMonitorSchema = z
  .object({
    id,
    project: id,
    name: z.string().min(1),
    kind: z.string().min(1),
    url: z.string(),
    predicate: z.string().optional(),
    predicateEquals: z.string().optional(),
    intervalSeconds: z.number().finite().int().positive().optional(),
    failureThreshold: z.number().finite().int().positive().optional(),
    recoveryThreshold: z.number().finite().int().positive().optional(),
    thresholdsSet: z.boolean().optional(),
    address: z.string().optional(),
    recordType: z.string().optional(),
    expected: z.string().optional(),
    warnDays: z.number().finite().int().nonnegative().optional(),
    bodyContains: z.string().optional(),
    maxLatencyMs: z.number().finite().int().nonnegative().optional(),
    expectedStatus: z.number().finite().int().positive().optional(),
    severity: z.string().optional(),
    public: z.boolean().optional(),
    probeCredential: z.string().optional(),
    sha256: z.string().optional(),
    routingProfile: z.string().optional(),
    hubName: z.string().optional(),
    hubRegion: z.string().optional(),
  })
  .strict();

const catalogRouteSchema = z
  .object({
    recipient: z.string().optional(),
    conversation: z.string().optional(),
    groupName: z.string().optional(),
    webhookUrl: z.string().optional(),
    emailCredential: z.string().optional(),
    emailRecipients: z.array(z.string()).optional(),
    telegramCredential: z.string().optional(),
    telegramChat: z.string().optional(),
  })
  .strict();

const catalogTrialSchema = z
  .object({
    senderCredential: z.string().optional(),
    recipient: z.string().optional(),
    conversation: z.string().optional(),
    alertId: z.string().optional(),
  })
  .strict();

export const catalogDocumentSchema = z
  .object({
    version: z.literal(1),
    layer: z.literal("operator"),
    projects: z
      .array(catalogProjectSchema)
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "project id")),
    monitors: z
      .array(catalogMonitorSchema)
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "monitor id")),
    paused: z.array(z.string()).optional(),
    removedMonitors: z.array(z.string()).optional(),
    bindings: z.record(z.string(), z.string()).optional(),
    routes: z.record(z.string(), catalogRouteSchema).optional(),
    trials: z.record(z.string(), catalogTrialSchema).optional(),
  })
  .strict();

export const revisionsSchema = z
  .object({
    active: z.number().finite().int().nonnegative().nullable().optional(),
    revisions: z.array(
      z
        .object({
          id: z.number().finite().int().nonnegative(),
          hash: z.string().optional(),
          author: z.string().optional(),
          at: timestamp.optional(),
        })
        .passthrough(),
    ),
  })
  .passthrough();

export const credentialsSchema = z
  .object({
    credentials: z
      .array(
        z
          .object({
            id,
            usable: z.boolean().optional(),
            kind: z.string().optional(),
            fingerprint: z.string().optional(),
            projectId: z.string().optional(),
            purpose: z.string().optional(),
            publicKey: z.string().optional(),
          })
          .passthrough(),
      )
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "credential id")),
  })
  .passthrough();

export const installationSchema = z
  .object({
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
        failedAlertDays: optionalCount,
        closedIncidentDays: optionalCount,
      })
      .passthrough()
      .optional(),
    settings: z.array(
      z
        .object({
          name: z.string().min(1),
          value: z.string(),
          source: z.string().min(1),
        })
        .passthrough(),
    ),
  })
  .passthrough();

const transportEvidenceSchema = z
  .object({
    health: z.string().optional(),
    lastAcceptedMessageAt: optionalTimestamp,
    lastAcceptedPushAt: optionalTimestamp,
  })
  .passthrough();

export const transportsSchema = z
  .object({
    contract: z.string().min(1),
    projects: z
      .array(
        z
          .object({
            projectId: id,
            sampleStatus: z.string().optional(),
            latestDeliveries: z
              .array(
                z
                  .object({
                    destination: z.string().min(1),
                    alertId: id,
                    state: z.string().min(1),
                    messageState: z.string().nullable().optional(),
                    pushState: z.string().nullable().optional(),
                    updatedAt: optionalTimestamp,
                  })
                  .passthrough(),
              )
              .optional(),
            transports: z.record(z.string(), transportEvidenceSchema).optional(),
          })
          .passthrough(),
      )
      .superRefine((rows, ctx) => {
        const seen = new Set<string>();
        for (const [index, row] of rows.entries()) {
          if (seen.has(row.projectId)) {
            ctx.addIssue({
              code: "custom",
              message: "duplicate project id",
              path: [index, "projectId"],
            });
          }
          seen.add(row.projectId);
        }
      }),
  })
  .passthrough();

export const diagnosticsSchema = z
  .object({
    monitors: z
      .array(
        z
          .object({
            id,
            projectId: z.string().optional(),
            enabled: z.boolean(),
            status: z.enum(MONITOR_STATUSES),
            lastCheckedAt: optionalTimestamp,
            errorCode: z.string().nullable().optional(),
            heartbeat: z
              .object({
                receivedAt: optionalTimestamp,
                progressChangedAt: optionalTimestamp,
              })
              .passthrough()
              .nullable()
              .optional(),
          })
          .passthrough(),
      )
      .superRefine((rows, ctx) => uniqueIds(rows, ctx, "monitor id")),
  })
  .passthrough();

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

export function knownMonitorStatus(status: string): boolean {
  return (MONITOR_STATUSES as readonly string[]).includes(status);
}

export function knownDeliveryState(state: string): boolean {
  return (DELIVERY_STATES as readonly string[]).includes(state);
}
