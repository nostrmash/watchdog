// Deterministic operator-dashboard fixtures. Values are sanitized and contain
// no production tokens, credentials, or customer data.

export const NOW = Date.UTC(2026, 11, 19, 12, 0, 0);
export const DAY = 86400000;
export const FIRST_DAY = NOW - 89 * DAY;
export const FIXTURE_TOKEN = "dashboard-fixture-operator-token";

const PROJECTS = [
  { id: "smartflowsocial", name: "SmartFlowSocial" },
  { id: "nostrmash", name: "NostrMash" },
];

function days(recorded, failAt) {
  return Array.from({ length: 90 }, (_, index) => {
    if (index < 90 - recorded) return null;
    if (failAt && failAt.indexOf(index) !== -1) return 0.4;
    return 1;
  });
}

function monitor(fields) {
  return {
    id: fields.id,
    projectId: fields.projectId,
    name: fields.name,
    kind: fields.kind || "http_json",
    severity: fields.severity || "critical",
    intervalSeconds: 60,
    enabled: fields.enabled !== false,
    public: Boolean(fields.public),
    status: fields.status || "healthy",
    maintenance: fields.maintenance || null,
    stale: Boolean(fields.stale),
    lastCheckAt: fields.lastCheckAt == null ? NOW - 8000 : fields.lastCheckAt,
    lastSuccessAt: fields.lastSuccessAt == null ? NOW - 8000 : fields.lastSuccessAt,
    latencyMs: fields.latencyMs == null ? 42 : fields.latencyMs,
    consecutiveFailures: fields.consecutiveFailures || 0,
    errorClass: fields.errorClass || null,
    security: fields.security || null,
    uptime: fields.uptime || { "7d": 1, "30d": 1, "90d": 1 },
    dailyUptime: fields.dailyUptime || days(90),
  };
}

function security(fields) {
  return {
    coverage: fields.coverage || "complete",
    errorCode: fields.errorCode || null,
    vendor: fields.vendor || "github",
    attemptedAt: fields.attemptedAt == null ? NOW - 3600000 : fields.attemptedAt,
    succeededAt: fields.succeededAt == null ? NOW - 3600000 : fields.succeededAt,
    advisoriesCheckedAt:
      fields.advisoriesCheckedAt == null ? NOW - 3600000 : fields.advisoriesCheckedAt,
    releasesCheckedAt: fields.releasesCheckedAt == null ? NOW - 3600000 : fields.releasesCheckedAt,
    advisoriesStale: Boolean(fields.advisoriesStale),
    releasesStale: Boolean(fields.releasesStale),
    advisoriesState: fields.advisoriesState || "fresh",
    releasesState: fields.releasesState || "fresh",
    consecutiveFailures: fields.consecutiveFailures || 0,
  };
}

function overview(monitors, extra) {
  return {
    generatedAt: NOW,
    operator: true,
    monitoringEnabled: extra.monitoringEnabled !== false,
    alertsEnabled: extra.alertsEnabled !== false,
    recording: extra.recording !== false,
    scheduler: extra.scheduler || {
      state: "fresh",
      successAt: NOW - 7000,
      catalogRevision: 4,
      headRevision: 4,
    },
    projects: PROJECTS,
    monitors,
    maintenanceWindows: extra.maintenanceWindows || [],
    firstDay: FIRST_DAY,
  };
}

function healthyMonitors() {
  return [
    monitor({
      id: "sfs-web",
      projectId: "smartflowsocial",
      name: "SmartFlowSocial app readiness",
      public: true,
    }),
    monitor({
      id: "sfs-alby-hub",
      projectId: "smartflowsocial",
      name: "Alby Hub",
      kind: "alby_hub",
      security: security({}),
    }),
    monitor({
      id: "sfs-btcpay",
      projectId: "smartflowsocial",
      name: "BTCPay Server",
      kind: "btcpay",
      security: security({}),
    }),
    monitor({
      id: "nm-api",
      projectId: "nostrmash",
      name: "NostrMash API readiness",
    }),
    monitor({
      id: "sfs-worker",
      projectId: "smartflowsocial",
      name: "SmartFlowSocial worker loop",
      kind: "signed_heartbeat",
    }),
  ];
}

function baseBundle(name, monitors, extra) {
  extra = extra || {};
  return {
    name,
    overview: overview(monitors, extra),
    openIncidents: extra.openIncidents || [],
    closedIncidents: extra.closedIncidents || [],
    failed: extra.failed || [],
    failedCounts: extra.failedCounts || { active: (extra.failed || []).length, dismissed: 0 },
    dismissed: extra.dismissed || [],
    deliveries: extra.deliveries || [],
    transports: extra.transports || {
      contract: "watchdog-transport-health-v1",
      projects: [
        {
          projectId: "smartflowsocial",
          sampleStatus: "current",
          transports: {
            marmot: {
              health: extra.alertsEnabled === false ? "disabled" : "healthy",
              lastAcceptedMessageAt: NOW - 120000,
              lastAcceptedPushAt: NOW - 120000,
            },
          },
        },
        {
          projectId: "nostrmash",
          sampleStatus: "current",
          transports: {
            marmot: {
              health: extra.alertsEnabled === false ? "disabled" : "healthy",
              lastAcceptedMessageAt: NOW - 180000,
              lastAcceptedPushAt: NOW - 180000,
            },
          },
        },
      ],
    },
    diagnostics: extra.diagnostics || {
      monitors: [
        {
          id: "sfs-worker",
          heartbeat: {
            receivedAt: NOW - 15000,
            progressChangedAt: NOW - 3600000,
            idle: true,
            staleAfterSeconds: 180,
            progressAfterSeconds: 900,
          },
        },
      ],
    },
    history: extra.history || {
      windows: {
        "24h": { uptime: 1, checks: 80, down: 0, averageLatencyMs: 41 },
        "7d": { uptime: 1, checks: 500, down: 0, averageLatencyMs: 43 },
        "30d": { uptime: 0.999, checks: 2000, down: 2, averageLatencyMs: 44 },
        "90d": { uptime: 0.998, checks: 6000, down: 8, averageLatencyMs: 45 },
      },
      days: Array.from({ length: 90 }, (_, index) => ({
        day: FIRST_DAY + index * DAY,
        uptime: index < 12 ? null : 1,
      })),
      checks: [
        { at: NOW - 8000, status: "healthy", latencyMs: 42, errorClass: null },
        { at: NOW - 68000, status: "healthy", latencyMs: 39, errorClass: null },
        { at: NOW - 128000, status: "healthy", latencyMs: 51, errorClass: null },
      ],
    },
  };
}

export function fixture(name) {
  if (name === "healthy") {
    return baseBundle("healthy", healthyMonitors(), {
      closedIncidents: [
        {
          id: "inc-closed-healthy",
          monitorId: "nm-api",
          severity: "critical",
          status: "closed",
          openedAt: NOW - 2 * DAY,
          closedAt: NOW - 2 * DAY + 180000,
          durationMs: 180000,
          closeReason: "recovered",
        },
      ],
      deliveries: [
        {
          id: "del-ok",
          incidentId: "",
          monitorId: "sfs-web",
          destination: "marmot",
          state: "relay_accepted",
          messageState: "relay_accepted",
          pushState: "relay_accepted",
          updatedAt: NOW - 120000,
          words: ["relay_accepted"],
        },
      ],
    });
  }
  if (name === "critical") {
    const monitors = healthyMonitors().map((row) =>
      row.id === "sfs-web"
        ? monitor({
            ...row,
            status: "down",
            consecutiveFailures: 4,
            errorClass: "timeout",
            lastSuccessAt: NOW - 240000,
            dailyUptime: days(40, [88, 89]),
            uptime: { "7d": 0.91, "30d": 0.97, "90d": 0.98 },
          })
        : row,
    );
    return baseBundle("critical", monitors, {
      openIncidents: [
        {
          id: "inc-critical-1",
          monitorId: "sfs-web",
          severity: "critical",
          kind: "outage",
          status: "open",
          openedAt: NOW - 180000,
          openReason: "The readiness URL timed out.",
          errorClass: "timeout",
          reminderCount: 1,
        },
      ],
    });
  }
  if (name === "multi-critical") {
    const monitors = healthyMonitors().map((row) =>
      row.id === "sfs-web" || row.id === "nm-api"
        ? monitor({ ...row, status: "down", errorClass: "timeout", consecutiveFailures: 3 })
        : row,
    );
    return baseBundle("multi-critical", monitors, {
      openIncidents: [
        {
          id: "inc-a",
          monitorId: "sfs-web",
          severity: "critical",
          kind: "outage",
          status: "open",
          openedAt: NOW - 900000,
          openReason: "The readiness URL timed out.",
          reminderCount: 2,
        },
        {
          id: "inc-b",
          monitorId: "nm-api",
          severity: "critical",
          kind: "outage",
          status: "open",
          openedAt: NOW - 600000,
          openReason: "The API stopped answering.",
          reminderCount: 1,
        },
      ],
    });
  }
  if (name === "coverage-gap") {
    const monitors = healthyMonitors().map((row) =>
      row.id === "sfs-alby-hub"
        ? monitor({
            ...row,
            status: "healthy",
            security: security({
              coverage: "unavailable",
              errorCode: "timeout",
              advisoriesState: "unavailable",
              releasesState: "cached",
              advisoriesStale: true,
              succeededAt: NOW - 8 * 3600000,
            }),
          })
        : row.id === "sfs-btcpay"
          ? monitor({
              ...row,
              status: "down",
              errorClass: "http_status",
              consecutiveFailures: 2,
              security: security({
                coverage: "unavailable",
                errorCode: "unavailable",
                advisoriesState: "unavailable",
                releasesState: "unavailable",
              }),
            })
          : row,
    );
    return baseBundle("coverage-gap", monitors, {
      openIncidents: [
        {
          id: "inc-btcpay",
          monitorId: "sfs-btcpay",
          severity: "critical",
          kind: "outage",
          status: "open",
          openedAt: NOW - 120000,
          openReason: "BTCPay returned an unexpected status.",
          reminderCount: 0,
        },
      ],
    });
  }
  if (name === "stale") {
    return baseBundle(
      "stale",
      healthyMonitors().map((row) => monitor({ ...row, stale: true, lastCheckAt: NOW - 600000 })),
      {
        scheduler: {
          state: "stale",
          successAt: NOW - 600000,
          catalogRevision: 4,
          headRevision: 4,
        },
      },
    );
  }
  if (name === "partial-history") {
    return baseBundle(
      "partial-history",
      healthyMonitors().map((row) =>
        monitor({
          ...row,
          dailyUptime: days(12),
          uptime: { "7d": 1, "30d": 1, "90d": 1 },
        }),
      ),
    );
  }
  if (name === "notifications") {
    return baseBundle("notifications", healthyMonitors(), {
      failed: [
        {
          id: "fail-1",
          monitorId: "sfs-web",
          destination: "marmot",
          updatedAt: NOW - 400000,
          attemptCount: 3,
          incidentId: "inc-old",
          lastError: "relay_timeout",
        },
      ],
      failedCounts: { active: 12, dismissed: 1 },
      deliveries: [
        {
          id: "fail-1",
          incidentId: "inc-old",
          monitorId: "sfs-web",
          destination: "marmot",
          state: "failed",
          messageState: "rejected",
          pushState: "not_attempted",
          updatedAt: NOW - 400000,
          words: ["failed"],
        },
        {
          id: "del-relay",
          incidentId: "",
          monitorId: "nm-api",
          destination: "marmot",
          state: "relay_accepted",
          messageState: "relay_accepted",
          pushState: "unobservable",
          updatedAt: NOW - 90000,
          words: ["relay_accepted"],
        },
      ],
      transports: {
        contract: "watchdog-transport-evidence-v1",
        projects: [
          {
            projectId: "smartflowsocial",
            latestDeliveries: [
              {
                destination: "marmot",
                state: "relay_accepted",
                messageState: "relay_accepted",
                pushState: "relay_accepted",
                updatedAt: NOW - 86400000,
              },
            ],
          },
          { projectId: "nostrmash", latestDeliveries: [] },
        ],
      },
      alertsEnabled: false,
    });
  }
  if (name === "paused") {
    return baseBundle(
      "paused",
      healthyMonitors().map((row, index) =>
        index === 0 ? row : monitor({ ...row, enabled: false, status: "disabled" }),
      ),
    );
  }
  if (name === "recovered-open") {
    return baseBundle("recovered-open", healthyMonitors(), {
      openIncidents: [
        {
          id: "inc-recovered",
          monitorId: "sfs-web",
          severity: "warning",
          kind: "outage",
          status: "open",
          openedAt: NOW - 7200000,
          openReason: "The readiness URL timed out.",
          reminderCount: 1,
        },
      ],
      closedIncidents: [
        {
          id: "inc-closed",
          monitorId: "nm-api",
          severity: "critical",
          status: "closed",
          openedAt: NOW - 3 * DAY,
          closedAt: NOW - 3 * DAY + 120000,
          durationMs: 120000,
          closeReason: "recovered",
        },
      ],
    });
  }
  if (name === "long-names") {
    return baseBundle("long-names", [
      monitor({
        id: "long-1",
        projectId: "smartflowsocial",
        name: "SmartFlowSocial extremely long readiness monitor name used to test truncation",
      }),
      monitor({
        id: "sfs-alby-hub",
        projectId: "smartflowsocial",
        name: "Alby Hub",
        kind: "alby_hub",
        security: security({ coverage: "partial" }),
      }),
    ]);
  }
  if (name === "empty") {
    return baseBundle("empty", [], { openIncidents: [], deliveries: [], failed: [] });
  }
  if (name === "missing-history") {
    return baseBundle(
      "missing-history",
      healthyMonitors().map((row) =>
        monitor({
          ...row,
          dailyUptime: days(0),
          uptime: { "7d": null, "30d": null, "90d": null },
        }),
      ),
      {
        history: {
          windows: {
            "24h": { uptime: null, checks: 0, down: 0, averageLatencyMs: null },
            "7d": { uptime: null, checks: 0, down: 0, averageLatencyMs: null },
            "30d": { uptime: null, checks: 0, down: 0, averageLatencyMs: null },
            "90d": { uptime: null, checks: 0, down: 0, averageLatencyMs: null },
          },
          days: Array.from({ length: 90 }, (_, index) => ({
            day: FIRST_DAY + index * DAY,
            uptime: null,
          })),
          checks: [],
        },
      },
    );
  }
  if (name === "many-findings") {
    const monitors = Array.from({ length: 23 }, (_, index) =>
      monitor({
        id: "gap-" + String(index + 1).padStart(2, "0"),
        projectId: index < 12 ? "smartflowsocial" : "nostrmash",
        name: "Coverage monitor " + (index + 1),
        kind: index % 2 === 0 ? "alby_hub" : "btcpay",
        security: security({ coverage: "partial" }),
      }),
    );
    return baseBundle("many-findings", monitors);
  }
  if (name === "many-monitors") {
    const monitors = Array.from({ length: 120 }, (_, index) =>
      monitor({
        id: "mon-" + String(index + 1).padStart(3, "0"),
        projectId: index % 2 === 0 ? "smartflowsocial" : "nostrmash",
        name: "Fixture monitor " + (index + 1),
        status: index === 0 ? "down" : index === 1 ? "degraded" : "healthy",
        errorClass: index === 0 ? "timeout" : null,
        consecutiveFailures: index === 0 ? 3 : 0,
      }),
    );
    return baseBundle("many-monitors", monitors, {
      openIncidents: [
        {
          id: "inc-many",
          monitorId: "mon-001",
          severity: "critical",
          kind: "outage",
          status: "open",
          openedAt: NOW - 180000,
          openReason: "The fixture monitor timed out.",
          reminderCount: 0,
        },
      ],
    });
  }
  throw new Error("unknown fixture " + name);
}

export const FIXTURE_NAMES = [
  "healthy",
  "critical",
  "multi-critical",
  "coverage-gap",
  "stale",
  "partial-history",
  "notifications",
  "paused",
  "recovered-open",
  "long-names",
  "empty",
  "missing-history",
  "many-findings",
  "many-monitors",
];
