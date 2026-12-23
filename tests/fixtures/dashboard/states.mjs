// Deterministic operator-dashboard fixtures. Values are sanitized and contain
// no production tokens, credentials, or customer data.

export const NOW = Date.UTC(2026, 11, 19, 12, 0, 0);
export const DAY = 86400000;
const HOUR = 3600000;
const MINUTE = 60000;
export const FIRST_DAY = Math.floor(NOW / DAY) * DAY - 89 * DAY;
export const FIXTURE_TOKEN = "dashboard-fixture-operator-token";

const PROJECTS = [
  { id: "smartflowsocial", name: "SmartFlowSocial" },
  { id: "nostrmash", name: "NostrMash" },
];

/* The same sequence on every machine. */
function sequence(seed) {
  let value = seed;
  return () => {
    value = (value * 1103515245 + 12345) % 2147483648;
    return value / 2147483648;
  };
}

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
    lastCheckAt: fields.lastCheckAt === undefined ? NOW - 8000 : fields.lastCheckAt,
    lastSuccessAt: fields.lastSuccessAt === undefined ? NOW - 8000 : fields.lastSuccessAt,
    latencyMs: fields.latencyMs === undefined ? 42 : fields.latencyMs,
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
    attemptedAt: fields.attemptedAt == null ? NOW - HOUR : fields.attemptedAt,
    succeededAt: fields.succeededAt === undefined ? NOW - HOUR : fields.succeededAt,
    advisoriesCheckedAt:
      fields.advisoriesCheckedAt == null ? NOW - HOUR : fields.advisoriesCheckedAt,
    releasesCheckedAt: fields.releasesCheckedAt == null ? NOW - HOUR : fields.releasesCheckedAt,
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
      error: null,
      catalogRevision: 4,
      headRevision: 4,
    },
    projects: extra.projects || PROJECTS,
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
      latencyMs: 184,
    }),
    monitor({
      id: "sfs-alby-hub",
      projectId: "smartflowsocial",
      name: "Alby Hub",
      kind: "alby_hub",
      latencyMs: 96,
      security: security({}),
    }),
    monitor({
      id: "sfs-btcpay",
      projectId: "smartflowsocial",
      name: "BTCPay Server",
      kind: "btcpay",
      latencyMs: 231,
      security: security({}),
    }),
    monitor({
      id: "nm-api",
      projectId: "nostrmash",
      name: "NostrMash API readiness",
      latencyMs: 42,
    }),
    monitor({
      id: "sfs-worker",
      projectId: "smartflowsocial",
      name: "SmartFlowSocial worker loop",
      kind: "signed_heartbeat",
      latencyMs: null,
    }),
  ];
}

function totals(checks, down, latency) {
  return {
    checks,
    healthy: checks - down,
    degraded: 0,
    down,
    inconclusive: 0,
    uptime: checks ? Math.round(((checks - down) / checks) * 1000000) / 1000000 : null,
    averageLatencyMs: checks ? latency : null,
    maxLatencyMs: checks ? latency * 3 : null,
  };
}

/* The shape `/v1/monitors/<id>/uptime` and `/history` answer with. A day that
   recorded nothing is absent from `days`, as it is on a real server. */
function history(fields) {
  const recorded = fields.recorded == null ? 90 : fields.recorded;
  const failAt = fields.failAt || [];
  const next = sequence(fields.seed || 7);
  const stored = [];
  for (let index = 90 - recorded; index < 90; index += 1) {
    const dayStart = FIRST_DAY + index * DAY;
    const down = failAt.indexOf(index) !== -1 ? 864 : 0;
    stored.push({
      ...totals(1440, down, 40 + Math.round(next() * 12)),
      date: new Date(dayStart).toISOString().slice(0, 10),
      dayStart,
    });
  }
  const within = (length) => stored.filter((day) => day.dayStart > NOW - length * DAY);
  const sum = (list) =>
    totals(
      list.reduce((count, day) => count + day.checks, 0),
      list.reduce((count, day) => count + day.down, 0),
      44,
    );
  const failing = fields.failing || 0;
  const checks =
    fields.checks ||
    Array.from({ length: fields.samples == null ? 20 : fields.samples }, (_, index) => {
      const down = index < failing;
      return {
        at: NOW - 8000 - index * MINUTE,
        status: down ? "down" : "healthy",
        latencyMs: down
          ? null
          : (fields.latency || 40) + Math.round(next() * (fields.jitter || 24)),
        errorClass: down ? "timeout" : null,
      };
    });
  return {
    windows: {
      "24h": recorded ? totals(1440, failing, 43) : totals(0, 0, 0),
      "7d": sum(within(7)),
      "30d": sum(within(30)),
      "90d": sum(stored),
    },
    days: stored,
    checks,
    nextBefore: fields.nextBefore || null,
  };
}

const RECIPIENT = "npub1fixturerecipientonly";

function defaultCatalog() {
  return {
    revision: 4,
    layer: {
      version: 1,
      layer: "operator",
      projects: [
        { id: "smartflowsocial", name: "SmartFlowSocial", senderCredential: "cred-sfs-sender" },
        { id: "nostrmash", name: "NostrMash", senderCredential: "cred-nm-sender" },
      ],
      monitors: [
        {
          id: "sfs-web",
          project: "smartflowsocial",
          name: "SmartFlowSocial app readiness",
          kind: "http_json",
          url: "https://app.example.test/readyz",
          predicate: "/status",
          predicateEquals: "ok",
          intervalSeconds: 60,
          failureThreshold: 2,
          recoveryThreshold: 2,
          thresholdsSet: true,
          severity: "critical",
          public: true,
        },
        {
          id: "nm-api",
          project: "nostrmash",
          name: "NostrMash API readiness",
          kind: "http",
          url: "https://api.example.test/healthz",
          expectedStatus: 200,
          maxLatencyMs: 2000,
          intervalSeconds: 120,
          failureThreshold: 3,
          recoveryThreshold: 2,
          thresholdsSet: true,
          severity: "critical",
          public: false,
        },
      ],
      paused: [],
      removedMonitors: ["sfs-legacy-relay"],
      routes: {
        smartflowsocial: { recipient: RECIPIENT, conversation: "direct" },
        nostrmash: {
          recipient: RECIPIENT,
          conversation: "group",
          groupName: "NostrMash operations",
          webhookUrl: "https://hooks.example.test/watchdog",
        },
      },
    },
    revisions: [
      { id: 4, hash: "fixture-4", author: "operator", at: NOW - 2 * DAY },
      { id: 3, hash: "fixture-3", author: "operator", at: NOW - 9 * DAY },
      { id: 2, hash: "fixture-2", author: "setup", at: NOW - 30 * DAY },
      { id: 1, hash: "fixture-1", author: "setup", at: NOW - 31 * DAY },
    ],
    credentials: [
      {
        id: "cred-sfs-sender",
        projectId: "smartflowsocial",
        purpose: "nostr_sender",
        usable: true,
      },
      { id: "cred-nm-sender", projectId: "nostrmash", purpose: "nostr_sender", usable: true },
      { id: "cred-sfs-alby", projectId: "smartflowsocial", purpose: "probe", usable: true },
      { id: "cred-nm-mail", projectId: "nostrmash", purpose: "email", usable: false },
    ],
  };
}

function effectiveRoute(fields) {
  const given = fields || {};
  return {
    recipient: given.recipient || {
      configured: given.recipientConfigured !== false,
      source: given.recipientConfigured === false ? "none" : "catalog",
      editable: true,
      fingerprint: given.recipientConfigured === false ? "" : "npub1f…ture",
    },
    sender: given.sender || {
      configured: given.senderConfigured !== false,
      source: given.senderConfigured === false ? "none" : "catalog",
    },
    channels: given.channels || {
      marmot: { enabled: true, required: true, source: "environment" },
      nip17: { enabled: true, required: false, source: "environment" },
      telegram: { enabled: given.telegramEnabled === true, required: false, source: "default" },
      webhook: {
        enabled: given.webhookEnabled !== false,
        required: false,
        source: "default",
      },
      email: { enabled: given.emailEnabled === true, required: false, source: "default" },
    },
    alertsEnabled: given.alertsEnabled !== false,
    nip17Enabled: given.nip17Enabled !== false,
    marmotEnabled: given.marmotEnabled !== false,
  };
}

function onboarding(fields) {
  const given = fields || {};
  return {
    project: true,
    sender: given.sender !== false,
    recipient: given.recipient !== false,
    conversation: given.conversation || "direct",
    join: given.join || "joined",
    recipientTokenReady:
      given.recipientTokenReady !== false && (given.join || "joined") === "joined",
    authority: given.authority || "authenticated",
    effective: effectiveRoute({
      ...(given.effective || {}),
      recipientConfigured: given.recipient !== false,
      senderConfigured: given.sender !== false,
    }),
  };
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
      projects: (extra.projects || PROJECTS).map((project, index) => ({
        projectId: project.id,
        sampleStatus: "current",
        transports: {
          marmot: {
            health: extra.alertsEnabled === false ? "disabled" : "healthy",
            lastAcceptedMessageAt: NOW - (index + 2) * MINUTE,
            lastAcceptedPushAt: NOW - (index + 2) * MINUTE,
          },
        },
      })),
    },
    diagnostics: extra.diagnostics || {
      monitors: [
        {
          id: "sfs-worker",
          projectId: "smartflowsocial",
          enabled: true,
          status: "healthy",
          lastCheckedAt: NOW - 15000,
          errorCode: null,
          heartbeat: {
            receivedAt: NOW - 15000,
            progressChangedAt: NOW - HOUR,
            idle: true,
            staleAfterSeconds: 180,
            progressAfterSeconds: 900,
          },
        },
      ],
    },
    history: extra.history || history({ recorded: 78 }),
    historyBy: extra.historyBy || {},
    catalog: extra.catalog || defaultCatalog(),
    onboarding: extra.onboarding || { "*": onboarding() },
  };
}

function closed(id, monitorId, openedAgo, lastedMs, severity) {
  return {
    id,
    monitorId,
    projectId: monitorId.indexOf("nm-") === 0 ? "nostrmash" : "smartflowsocial",
    severity: severity || "critical",
    kind: "outage",
    status: "closed",
    openedAt: NOW - openedAgo,
    closedAt: NOW - openedAgo + lastedMs,
    durationMs: lastedMs,
    openReason: "The readiness URL timed out.",
    closeReason: "recovered",
    reminderCount: 0,
    ackedAt: null,
    silencedUntil: null,
    errorClass: null,
  };
}

function open(id, monitorId, openedAgo, fields) {
  const given = fields || {};
  return {
    id,
    monitorId,
    projectId:
      given.projectId || (monitorId.indexOf("nm-") === 0 ? "nostrmash" : "smartflowsocial"),
    severity: given.severity || "critical",
    kind: given.kind || "outage",
    status: "open",
    openedAt: NOW - openedAgo,
    closedAt: null,
    durationMs: null,
    openReason: given.openReason || "The readiness URL timed out.",
    closeReason: null,
    errorClass: given.errorClass || "timeout",
    reminderCount: given.reminderCount || 0,
    ackedAt: given.ackedAt || null,
    silencedUntil: given.silencedUntil || null,
  };
}

function delivery(id, monitorId, fields) {
  return {
    id,
    incidentId: fields.incidentId || "",
    monitorId,
    destination: fields.destination || "marmot",
    state: fields.state,
    messageState: fields.messageState === undefined ? fields.state : fields.messageState,
    pushState: fields.pushState === undefined ? null : fields.pushState,
    updatedAt: NOW - fields.ago,
    dismissedAt: fields.dismissedAt || null,
    words: fields.words || [fields.state],
  };
}

function failure(id, monitorId, fields) {
  return {
    id,
    monitorId,
    destination: fields.destination || "marmot",
    updatedAt: NOW - fields.ago,
    attemptCount: fields.attemptCount || 3,
    incidentId: fields.incidentId || "",
    dismissedAt: fields.dismissedAt || null,
    lastError: fields.lastError || "relay_rejected",
    transportFailure: fields.transportFailure || null,
  };
}

/* Fourteen monitors in two projects, two of them paused, as the reviewed
   production installation has. */
function estateMonitors() {
  const names = [
    ["sfs-web", "smartflowsocial", "SmartFlowSocial app readiness", "http_json"],
    ["sfs-api", "smartflowsocial", "SmartFlowSocial API", "http"],
    ["sfs-worker", "smartflowsocial", "SmartFlowSocial worker loop", "signed_heartbeat"],
    ["sfs-alby-hub", "smartflowsocial", "Alby Hub", "alby_hub"],
    ["sfs-btcpay", "smartflowsocial", "BTCPay Server", "btcpay"],
    ["sfs-relay", "smartflowsocial", "SmartFlowSocial relay", "nostr_relay"],
    ["sfs-blossom", "smartflowsocial", "Media store", "blossom"],
    ["sfs-dns", "smartflowsocial", "Apex DNS", "dns"],
    ["nm-api", "nostrmash", "NostrMash API readiness", "http_json"],
    ["nm-web", "nostrmash", "NostrMash web", "http"],
    ["nm-relay", "nostrmash", "NostrMash relay", "nostr_relay"],
    ["nm-esplora", "nostrmash", "Esplora", "esplora"],
    ["nm-lightning", "nostrmash", "Lightning node", "lightning"],
    ["nm-primal", "nostrmash", "Primal cache", "primal_ws"],
  ];
  const next = sequence(11);
  return names.map(([id, projectId, name, kind], index) =>
    monitor({
      id,
      projectId,
      name,
      kind,
      latencyMs: kind === "signed_heartbeat" ? null : 30 + Math.round(next() * 260),
      enabled: index !== 6 && index !== 13,
      status: index === 6 || index === 13 ? "disabled" : "healthy",
      security: kind === "alby_hub" || kind === "btcpay" ? security({}) : null,
    }),
  );
}

export function fixture(name) {
  if (name === "service-versions") {
    const monitors = healthyMonitors();
    monitors.find((row) => row.id === "sfs-alby-hub").version = {
      installed: "1.2.0",
      latest: "v1.2.0",
      releaseUrl: "https://github.com/getAlby/hub/releases/tag/v1.2.0",
      releaseStale: false,
      updateAvailable: false,
    };
    monitors.find((row) => row.id === "sfs-btcpay").version = {
      installed: "2.4.2",
      latest: "v2.5.0",
      releaseUrl: "https://github.com/btcpayserver/btcpayserver/releases/tag/v2.5.0",
      releaseStale: false,
      updateAvailable: true,
    };
    return baseBundle("service-versions", monitors, {});
  }
  if (name === "healthy") {
    return baseBundle("healthy", healthyMonitors(), {
      closedIncidents: [closed("inc-closed-healthy", "nm-api", 2 * DAY, 180000)],
      deliveries: [
        delivery("del-ok", "sfs-web", {
          state: "relay_accepted",
          pushState: "relay_accepted",
          ago: 2 * MINUTE,
        }),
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
            latencyMs: null,
            lastSuccessAt: NOW - 240000,
            dailyUptime: days(40, [88, 89]),
            uptime: { "7d": 0.91, "30d": 0.97, "90d": 0.98 },
          })
        : row,
    );
    return baseBundle("critical", monitors, {
      openIncidents: [open("inc-critical-1", "sfs-web", 180000, { reminderCount: 1 })],
      historyBy: { "sfs-web": history({ recorded: 40, failAt: [88, 89], failing: 4, seed: 3 }) },
      deliveries: [
        delivery("del-critical", "sfs-web", {
          incidentId: "inc-critical-1",
          state: "relay_accepted",
          pushState: "relay_accepted",
          ago: 170000,
        }),
      ],
    });
  }
  if (name === "multi-critical") {
    const monitors = healthyMonitors().map((row) =>
      row.id === "sfs-web" || row.id === "nm-api"
        ? monitor({
            ...row,
            status: "down",
            errorClass: "timeout",
            latencyMs: null,
            consecutiveFailures: 3,
          })
        : row,
    );
    return baseBundle("multi-critical", monitors, {
      openIncidents: [
        open("inc-a", "sfs-web", 900000, { reminderCount: 2 }),
        open("inc-b", "nm-api", 600000, {
          reminderCount: 1,
          openReason: "The API stopped answering.",
        }),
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
              succeededAt: NOW - 8 * HOUR,
              consecutiveFailures: 3,
            }),
          })
        : row.id === "sfs-btcpay"
          ? monitor({
              ...row,
              status: "down",
              errorClass: "http_status",
              latencyMs: null,
              consecutiveFailures: 2,
              security: security({
                coverage: "unavailable",
                errorCode: "unavailable",
                advisoriesState: "unavailable",
                releasesState: "unavailable",
                succeededAt: null,
              }),
            })
          : row,
    );
    return baseBundle("coverage-gap", monitors, {
      openIncidents: [
        open("inc-btcpay", "sfs-btcpay", 120000, {
          openReason: "BTCPay returned an unexpected status.",
          errorClass: "http_status",
        }),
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
          error: null,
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
      { history: history({ recorded: 12 }) },
    );
  }
  if (name === "notifications") {
    return baseBundle("notifications", healthyMonitors(), {
      failed: [
        failure("fail-1", "sfs-web", {
          ago: 400000,
          incidentId: "inc-old",
          lastError: "relay_rejected",
        }),
      ],
      failedCounts: { active: 12, dismissed: 1 },
      dismissed: [
        failure("fail-dismissed", "nm-api", {
          ago: 3 * DAY,
          dismissedAt: NOW - 2 * DAY,
          destination: "webhook",
          lastError: "webhook_failed",
        }),
      ],
      deliveries: [
        delivery("fail-1", "sfs-web", {
          incidentId: "inc-old",
          state: "failed",
          messageState: "rejected",
          pushState: "not_attempted",
          ago: 400000,
          words: ["failed"],
        }),
        delivery("del-relay", "nm-api", {
          state: "relay_accepted",
          pushState: "unobservable",
          ago: 90000,
        }),
      ],
      transports: {
        contract: "watchdog-transport-evidence-v1",
        projects: [
          {
            projectId: "smartflowsocial",
            latestDeliveries: [
              {
                destination: "marmot",
                alertId: "del-relay",
                state: "relay_accepted",
                messageState: "relay_accepted",
                pushState: "relay_accepted",
                updatedAt: NOW - DAY,
              },
            ],
          },
          { projectId: "nostrmash", latestDeliveries: [] },
        ],
      },
      alertsEnabled: false,
    });
  }
  if (name === "delivery-matrix") {
    /* Every outbox state, each transport, a test record, and a record whose
       monitor is no longer in the catalog. */
    return baseBundle("delivery-matrix", healthyMonitors(), {
      openIncidents: [open("inc-web", "sfs-web", 25 * MINUTE, { ackedAt: NOW - 20 * MINUTE })],
      failed: [
        failure("out-failed-web", "sfs-web", { ago: 14 * MINUTE, incidentId: "inc-web" }),
        failure("out-failed-mail", "nm-api", {
          ago: 3 * HOUR,
          destination: "email",
          lastError: "email_failed",
        }),
        failure("out-failed-old", "sfs-btcpay", {
          ago: 9 * DAY,
          destination: "telegram",
          lastError: "telegram_failed",
        }),
      ],
      failedCounts: { active: 3, dismissed: 2 },
      dismissed: [
        failure("out-dismissed-1", "nm-api", {
          ago: 12 * DAY,
          dismissedAt: NOW - 11 * DAY,
          destination: "webhook",
          lastError: "webhook_failed",
        }),
        failure("out-dismissed-2", "retired-monitor", {
          ago: 20 * DAY,
          dismissedAt: NOW - 19 * DAY,
          lastError: "recipient_inbox_missing",
        }),
      ],
      deliveries: [
        delivery("out-queued", "sfs-web", {
          incidentId: "inc-web",
          state: "queued",
          messageState: "prepared",
          pushState: "pending",
          ago: 20000,
        }),
        delivery("out-retrying", "sfs-web", {
          incidentId: "inc-web",
          destination: "webhook",
          state: "retrying",
          messageState: "publication_attempted",
          ago: 95000,
        }),
        delivery("out-failed-web", "sfs-web", {
          incidentId: "inc-web",
          state: "failed",
          messageState: "rejected",
          pushState: "not_attempted",
          ago: 14 * MINUTE,
          words: ["failed", "dead_letter"],
        }),
        delivery("out-accepted", "sfs-web", {
          incidentId: "inc-web",
          state: "relay_accepted",
          pushState: "relay_accepted",
          ago: 24 * MINUTE,
          words: ["published", "push_trigger_accepted"],
        }),
        delivery("out-test", "test-smartflowsocial", {
          state: "relay_accepted",
          pushState: "unobservable",
          ago: 2 * HOUR,
        }),
        delivery("out-failed-mail", "nm-api", {
          destination: "email",
          state: "failed",
          messageState: "rejected",
          ago: 3 * HOUR,
          words: ["failed", "dead_letter"],
        }),
        delivery("out-telegram", "sfs-alby-hub", {
          destination: "telegram",
          state: "relay_accepted",
          messageState: "relay_accepted",
          ago: 5 * HOUR,
        }),
        delivery("out-retired", "retired-monitor", {
          state: "relay_accepted",
          pushState: "token_unavailable",
          ago: 2 * DAY,
        }),
        delivery("out-failed-old", "sfs-btcpay", {
          destination: "telegram",
          state: "failed",
          messageState: "rejected",
          ago: 9 * DAY,
          words: ["failed", "dead_letter"],
        }),
      ],
    });
  }
  if (name === "dismissed-history") {
    /* Terminal failures are all dismissed, but the attempt history still
       holds those rows as failed. Overview must stay clear of active
       problems, and Notifications must not call them Failed. */
    return baseBundle("dismissed-history", healthyMonitors(), {
      failed: [],
      failedCounts: { active: 0, dismissed: 2 },
      dismissed: [
        failure("out-dismissed-1", "nm-api", {
          ago: 12 * DAY,
          dismissedAt: NOW - 11 * DAY,
          destination: "webhook",
          lastError: "webhook_failed",
        }),
        failure("out-dismissed-2", "retired-monitor", {
          ago: 20 * DAY,
          dismissedAt: NOW - 19 * DAY,
          lastError: "recipient_inbox_missing",
        }),
      ],
      deliveries: [
        delivery("out-dismissed-1", "nm-api", {
          destination: "webhook",
          state: "failed",
          messageState: "rejected",
          ago: 12 * DAY,
          dismissedAt: NOW - 11 * DAY,
          words: ["failed", "dead_letter"],
        }),
        delivery("out-accepted", "sfs-web", {
          state: "relay_accepted",
          ago: 24 * MINUTE,
          words: ["published"],
        }),
      ],
    });
  }
  if (name === "env-route") {
    /* Delivery uses an environment recipient. The catalog route is empty. */
    const catalog = defaultCatalog();
    catalog.layer.routes = {};
    return baseBundle("env-route", healthyMonitors(), {
      catalog,
      onboarding: {
        "*": onboarding({
          recipient: false,
          sender: true,
          join: "joined",
          effective: {
            recipient: {
              configured: true,
              source: "environment",
              editable: false,
              fingerprint: "npub1f…ture",
            },
            sender: { configured: true, source: "environment" },
            channels: {
              marmot: { enabled: true, required: true, source: "environment" },
              nip17: { enabled: true, required: false, source: "default" },
              telegram: { enabled: false, required: false, source: "default" },
              webhook: { enabled: false, required: false, source: "default" },
              email: { enabled: false, required: false, source: "default" },
            },
            alertsEnabled: true,
            nip17Enabled: true,
            marmotEnabled: true,
          },
        }),
      },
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
        open("inc-recovered", "sfs-web", 2 * HOUR, { severity: "warning", reminderCount: 1 }),
      ],
      closedIncidents: [closed("inc-closed", "nm-api", 3 * DAY, 120000)],
    });
  }
  if (name === "long-names") {
    return baseBundle(
      "long-names",
      [
        monitor({
          id: "smartflowsocial-production-eu-central-primary-readiness-endpoint-monitor",
          projectId: "smartflowsocial",
          name: "SmartFlowSocial extremely long readiness monitor name used to test truncation and wrapping behaviour in every table",
          status: "down",
          latencyMs: null,
          errorClass: "tls_certificate_verification_failed_unexpected_intermediate",
          consecutiveFailures: 12,
        }),
        monitor({
          id: "sfs-alby-hub",
          projectId: "smartflowsocial",
          name: "Alby Hub",
          kind: "alby_hub",
          security: security({ coverage: "partial" }),
        }),
        monitor({
          id: "nm-supercalifragilistic",
          projectId: "nostrmash",
          name: "NostrMashPaymentsSettlementReconciliationWorkerWithoutAnySpacesInItsName",
          latencyMs: 12045,
        }),
      ],
      {
        projects: [
          {
            id: "smartflowsocial",
            name: "SmartFlowSocial production and staging environments (Europe)",
          },
          { id: "nostrmash", name: "NostrMash" },
        ],
        openIncidents: [
          open(
            "inc-long",
            "smartflowsocial-production-eu-central-primary-readiness-endpoint-monitor",
            45 * MINUTE,
            {
              openReason:
                "The TLS handshake failed because the presented certificate chain contained an unexpected intermediate certificate that is not trusted by the configured roots.",
              errorClass: "tls_certificate_verification_failed_unexpected_intermediate",
            },
          ),
        ],
      },
    );
  }
  if (name === "empty") {
    return baseBundle("empty", [], {
      catalog: {
        revision: 1,
        layer: {
          version: 1,
          layer: "operator",
          projects: [],
          monitors: [],
          paused: [],
          routes: {},
        },
        revisions: [],
        credentials: [],
      },
      diagnostics: { monitors: [] },
      transports: { contract: "watchdog-transport-health-v1", projects: [] },
    });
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
      { history: history({ recorded: 0, samples: 0 }) },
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
  if (name === "many-monitors" || name === "large-inventory" || name === "huge-inventory") {
    const count = name === "many-monitors" ? 120 : name === "large-inventory" ? 500 : 1000;
    const projects =
      name === "many-monitors"
        ? PROJECTS
        : Array.from({ length: name === "huge-inventory" ? 12 : 8 }, (_, index) => ({
            id: "project-" + (index + 1),
            name: "Fixture project " + (index + 1),
          }));
    const next = sequence(23);
    const monitors = Array.from({ length: count }, (_, index) =>
      monitor({
        id: "mon-" + String(index + 1).padStart(3, "0"),
        projectId: projects[index % projects.length].id,
        name: "Fixture monitor " + (index + 1),
        status: index === 0 ? "down" : index === 1 ? "degraded" : "healthy",
        errorClass: index === 0 ? "timeout" : null,
        latencyMs: index === 0 ? null : 20 + Math.round(next() * 400),
        consecutiveFailures: index === 0 ? 3 : 0,
      }),
    );
    return baseBundle(name, monitors, {
      projects,
      openIncidents: [
        open("inc-many", "mon-001", 180000, { openReason: "The fixture monitor timed out." }),
      ],
    });
  }
  if (name === "incident-history") {
    /* 130 resolved incidents over thirty-five days on three monitors, so a
       read of the latest 100 is truncated inside the 30-day range. One open incident
       began before the 7-day range, and some closed in under a minute. */
    const next = sequence(5);
    const affected = ["sfs-api", "nm-relay", "sfs-relay"];
    const resolved = Array.from({ length: 130 }, (_, index) => {
      const openedAgo = Math.round(2 * HOUR + index * 6.5 * HOUR + next() * 3 * HOUR);
      const lasted =
        index % 9 === 0
          ? 40000
          : Math.round((4 + next() * 90) * MINUTE * (index % 11 === 0 ? 6 : 1));
      return closed(
        "inc-h-" + String(index + 1).padStart(3, "0"),
        affected[index % 7 === 0 ? 2 : index % 3 === 0 ? 1 : 0],
        openedAgo,
        lasted,
        index % 4 === 0 ? "warning" : "critical",
      );
    });
    const monitors = estateMonitors().map((row) =>
      row.id === "sfs-api"
        ? monitor({
            ...row,
            status: "down",
            errorClass: "timeout",
            latencyMs: null,
            consecutiveFailures: 6,
            lastSuccessAt: NOW - 9 * DAY,
          })
        : row.id === "nm-esplora"
          ? monitor({ ...row, status: "degraded", errorClass: "slow_response", latencyMs: 4200 })
          : row,
    );
    return baseBundle("incident-history", monitors, {
      openIncidents: [
        open("inc-open-long", "sfs-api", 9 * DAY, { reminderCount: 14 }),
        open("inc-open-warn", "nm-esplora", 5 * HOUR, {
          severity: "warning",
          kind: "degraded",
          openReason: "Responses are slower than the configured limit.",
          errorClass: "slow_response",
          ackedAt: NOW - 4 * HOUR,
          silencedUntil: NOW + 20 * HOUR,
        }),
      ],
      closedIncidents: resolved,
    });
  }
  if (name === "attention-matrix") {
    /* One monitor is down with an outage incident, a failed delivery and a
       security gap, all at once. Another project has a monitor of the same
       name that is only degraded, and a monitor whose checks stopped while
       its own incident is open. None of these may hide another. */
    const monitors = [
      monitor({
        id: "sfs-api",
        projectId: "smartflowsocial",
        name: "API",
        status: "down",
        errorClass: "timeout",
        latencyMs: null,
        consecutiveFailures: 5,
        kind: "btcpay",
        security: security({
          coverage: "unavailable",
          errorCode: "timeout",
          advisoriesState: "unavailable",
          releasesState: "unavailable",
          succeededAt: NOW - 2 * DAY,
        }),
      }),
      monitor({
        id: "nm-api",
        projectId: "nostrmash",
        name: "API",
        status: "degraded",
        errorClass: "slow_response",
        latencyMs: 3900,
      }),
      monitor({ id: "sfs-web", projectId: "smartflowsocial", name: "Web", latencyMs: 120 }),
      monitor({
        id: "nm-worker",
        projectId: "nostrmash",
        name: "Worker",
        stale: true,
        lastCheckAt: NOW - 15 * MINUTE,
        kind: "signed_heartbeat",
        latencyMs: null,
      }),
      monitor({ id: "nm-web", projectId: "nostrmash", name: "Web", latencyMs: 88 }),
    ];
    return baseBundle("attention-matrix", monitors, {
      openIncidents: [
        open("inc-sfs-api", "sfs-api", 6 * MINUTE, { reminderCount: 1 }),
        open("inc-nm-web", "nm-web", 50 * MINUTE, {
          severity: "warning",
          kind: "degraded",
          openReason: "Responses were slower than the configured limit.",
          errorClass: "slow_response",
        }),
        /* The heartbeat incident and the stopped checks are two problems. */
        open("inc-nm-worker", "nm-worker", 20 * MINUTE, {
          severity: "warning",
          openReason: "No heartbeat arrived inside its window.",
          errorClass: "heartbeat_missing",
          ackedAt: NOW - 10 * MINUTE,
        }),
      ],
      failed: [
        failure("out-sfs-api", "sfs-api", { ago: 5 * MINUTE, incidentId: "inc-sfs-api" }),
        failure("out-sfs-web", "sfs-web", { ago: 2 * HOUR, destination: "webhook" }),
      ],
      deliveries: [
        delivery("out-sfs-api", "sfs-api", {
          incidentId: "inc-sfs-api",
          state: "failed",
          messageState: "rejected",
          pushState: "not_attempted",
          ago: 5 * MINUTE,
        }),
        delivery("out-sfs-web", "sfs-web", {
          destination: "webhook",
          state: "failed",
          messageState: "rejected",
          ago: 2 * HOUR,
        }),
      ],
    });
  }
  if (name === "read-only") {
    /* What the status read token is given: monitors, and nothing an operator reads. */
    const bundle = baseBundle("read-only", healthyMonitors());
    bundle.overview.operator = false;
    return bundle;
  }
  if (name === "new-install") {
    /* A server whose operator has saved nothing yet: the catalog read
       succeeds and has no revision and no document. */
    return baseBundle("new-install", healthyMonitors(), {
      catalog: { revision: null, layer: null, revisions: [], credentials: [] },
      onboarding: { "*": onboarding({ sender: false, recipient: false, join: "not_observed" }) },
    });
  }
  if (name === "readiness") {
    /* Four projects whose Nostr route is ready, joined without a push token,
       not configured, and unreadable. */
    const projects = [
      { id: "smartflowsocial", name: "SmartFlowSocial" },
      { id: "nostrmash", name: "NostrMash" },
      { id: "orders", name: "Orders" },
      { id: "ledger", name: "Ledger" },
    ];
    const catalog = defaultCatalog();
    catalog.layer.projects.push(
      { id: "orders", name: "Orders", senderCredential: "" },
      { id: "ledger", name: "Ledger", senderCredential: "cred-ledger-sender" },
    );
    catalog.layer.routes = {
      smartflowsocial: {
        recipient: RECIPIENT,
        conversation: "direct",
        telegramCredential: "cred-sfs-telegram",
        telegramChat: "-1000000000001",
      },
      nostrmash: {
        recipient: RECIPIENT,
        conversation: "group",
        groupName: "NostrMash operations",
        emailCredential: "cred-nm-mail",
        emailRecipients: [],
      },
      ledger: { recipient: RECIPIENT, conversation: "direct" },
    };
    return baseBundle(
      "readiness",
      healthyMonitors().concat([
        monitor({ id: "orders-api", projectId: "orders", name: "Orders API" }),
        monitor({ id: "ledger-api", projectId: "ledger", name: "Ledger API" }),
      ]),
      {
        projects,
        catalog,
        onboarding: {
          "*": onboarding(),
          smartflowsocial: onboarding({ effective: { telegramEnabled: true } }),
          nostrmash: onboarding({
            join: "tokens_missing",
            conversation: "group",
            effective: { emailEnabled: true },
          }),
          orders: onboarding({ join: "not_joined", sender: false, recipient: false }),
          ledger: onboarding({ join: "not_observed", authority: "unavailable" }),
        },
      },
    );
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
  "delivery-matrix",
  "paused",
  "recovered-open",
  "long-names",
  "empty",
  "missing-history",
  "many-findings",
  "many-monitors",
  "large-inventory",
  "huge-inventory",
  "incident-history",
  "attention-matrix",
  "readiness",
  "read-only",
  "new-install",
  "dismissed-history",
  "env-route",
];
