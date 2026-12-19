(() => {
  "use strict";

  const ATTENTION_RANK = {
    incident_critical: 0,
    down: 1,
    impairment: 2,
    incident: 3,
    stale: 4,
    degraded: 5,
    security: 6,
    warning: 7,
  };

  function emptyEvidence() {
    return {
      ok: false,
      stale: false,
      failed: false,
      observedAt: 0,
      error: "",
    };
  }

  function applyEvidence(previous, result, now) {
    const prior = previous || emptyEvidence();
    if (result && result.ok) {
      return {
        ok: true,
        stale: false,
        failed: false,
        observedAt: now || Date.now(),
        error: "",
      };
    }
    return {
      ok: prior.ok,
      stale: prior.ok,
      failed: true,
      observedAt: prior.observedAt,
      error: (result && result.error) || "unavailable",
    };
  }

  function evidenceCurrent(evidence) {
    return Boolean(evidence && evidence.ok && !evidence.stale && !evidence.failed);
  }

  function evidenceKnown(evidence) {
    return Boolean(evidence && evidence.ok);
  }

  function availabilityOf(monitor) {
    if (!monitor) return { kind: "", label: "Unknown", key: "unknown" };
    if (monitor.maintenance) return { kind: "info", label: "Maintenance", key: "maintenance" };
    if (monitor.status === "disabled" || monitor.enabled === false) {
      return { kind: "plain", label: "Paused", key: "paused" };
    }
    if (monitor.status === "down") return { kind: "bad", label: "Down", key: "down" };
    if (monitor.stale && monitor.status !== "down") {
      return { kind: "warn", label: "Stale", key: "stale" };
    }
    if (monitor.status === "degraded") return { kind: "warn", label: "Degraded", key: "degraded" };
    if (monitor.status === "misconfigured") {
      return { kind: "warn", label: "Misconfigured", key: "misconfigured" };
    }
    if (monitor.status === "healthy") return { kind: "ok", label: "Healthy", key: "healthy" };
    return { kind: "", label: "Unknown", key: "unknown" };
  }

  function coverageOf(security) {
    if (!security) return null;
    if (security.errorCode) {
      return {
        kind: "warn",
        label: "Unavailable",
        key: "unavailable",
        detail:
          "Vendor feed failed (" +
          security.errorCode +
          "). Missing coverage is not a vulnerability and does not mean the service is down.",
      };
    }
    if (security.advisoriesStale || security.releasesStale) {
      return {
        kind: "warn",
        label: "Stale",
        key: "stale",
        detail: "Last successful vendor evidence is older than the freshness window.",
      };
    }
    if (security.coverage === "complete") {
      return {
        kind: "ok",
        label: "Current",
        key: "current",
        detail: "Advisory and release feeds are complete and current.",
      };
    }
    if (security.coverage === "partial") {
      return {
        kind: "warn",
        label: "Incomplete",
        key: "incomplete",
        detail: "Coverage is incomplete. An incomplete feed is not a clean bill of health.",
      };
    }
    if (!security.coverage || security.coverage === "unknown") {
      return {
        kind: "",
        label: "Unknown",
        key: "unknown",
        detail: "Vendor coverage has not been established.",
      };
    }
    return {
      kind: "warn",
      label: security.coverage,
      key: security.coverage,
      detail:
        "Coverage is " + security.coverage + ". Incomplete evidence is not a clean assessment.",
    };
  }

  function coverageGap(monitor) {
    if (!monitor || monitor.maintenance || monitor.status === "disabled" || !monitor.security) {
      return false;
    }
    const coverage = coverageOf(monitor.security);
    return Boolean(coverage && coverage.key !== "current");
  }

  function uptimeCoverage(days) {
    const list = Array.isArray(days) ? days : [];
    const recorded = list.filter((ratio) => typeof ratio === "number").length;
    const failed = list.filter((ratio) => typeof ratio === "number" && ratio < 1).length;
    return {
      window: list.length,
      recorded: recorded,
      missing: list.length - recorded,
      failed: failed,
      partial: list.length > 0 && recorded < list.length,
    };
  }

  function uptimeCaption(coverage, percentText) {
    if (!coverage || coverage.window === 0) return "No daily history";
    if (coverage.recorded === 0) return "No recorded days in " + coverage.window + "-day window";
    const base =
      coverage.recorded +
      " of " +
      coverage.window +
      " days recorded" +
      (percentText ? " · " + percentText : "");
    return coverage.partial ? base + " · partial history" : base;
  }

  function countSummary(total, shown) {
    const all = Math.max(0, total || 0);
    const visible = Math.max(0, Math.min(shown || 0, all));
    return {
      total: all,
      shown: visible,
      truncated: visible < all,
      label: visible < all ? visible + " of " + all : String(all),
    };
  }

  function reportedCount(listed, reported) {
    const shown = Math.max(0, listed || 0);
    const total = typeof reported === "number" && reported >= shown ? reported : shown;
    return countSummary(total, shown);
  }

  function attentionLabel(item) {
    if (!item) return "Warning";
    if (item.bucket === "incident_critical") return "Critical";
    if (item.bucket === "down") return "Down";
    if (item.bucket === "impairment") return "Impaired";
    if (item.bucket === "incident") return "Incident";
    if (item.bucket === "stale") return "Stale";
    if (item.bucket === "degraded") return "Degraded";
    if (item.bucket === "security") return "Coverage";
    return "Warning";
  }

  function dedupeAttention(items) {
    const covered = {};
    for (const item of items) {
      if ((item.bucket === "incident_critical" || item.bucket === "incident") && item.service) {
        covered[item.service] = true;
      }
    }
    return items.filter((item) => {
      if (!item.service || !covered[item.service]) return true;
      return (
        item.bucket === "incident_critical" ||
        item.bucket === "incident" ||
        item.bucket === "security"
      );
    });
  }

  function timelineSpan(range) {
    if (range === "24h") return 86400000;
    if (range === "7d") return 7 * 86400000;
    return 30 * 86400000;
  }

  function preferredTimelineRange(incidents, now) {
    const list = Array.isArray(incidents) ? incidents : [];
    if (list.length === 0) return "7d";
    const oldest = list.reduce((min, incident) => {
      const opened = incident && typeof incident.openedAt === "number" ? incident.openedAt : now;
      return opened < min ? opened : min;
    }, now);
    const age = now - oldest;
    if (age <= 86400000) return "24h";
    if (age <= 7 * 86400000) return "7d";
    return "30d";
  }

  function attentionItem(fields) {
    return {
      key: fields.key,
      rank: ATTENTION_RANK[fields.bucket] == null ? 7 : ATTENTION_RANK[fields.bucket],
      bucket: fields.bucket,
      kind: fields.kind,
      title: fields.title,
      service: fields.service || "",
      project: fields.project || "",
      detail: fields.detail || "",
      age: fields.age || "",
      action: fields.action,
      sort: fields.sort || fields.title || fields.key,
    };
  }

  function sortAttention(items) {
    const order = { numeric: true, sensitivity: "base" };
    return items.slice().sort((left, right) => {
      return (
        left.rank - right.rank ||
        String(left.project).localeCompare(String(right.project), undefined, order) ||
        String(left.service).localeCompare(String(right.service), undefined, order) ||
        String(left.sort).localeCompare(String(right.sort), undefined, order) ||
        String(left.key).localeCompare(String(right.key), undefined, order)
      );
    });
  }

  function deliveryStage(state, message, push) {
    const outbox = state || "unknown";
    return {
      outbox: outbox,
      outboxLabel: outboxLabel(outbox),
      message: message || "",
      messageLabel: message ? stageLabel(message) : "No application-message evidence",
      push: push || "",
      pushLabel: push ? stageLabel(push) : "No push-trigger evidence",
      device: "unobservable",
      deviceLabel: "Device delivery is not observable from relay acceptance",
      relayAccepted: outbox === "relay_accepted" || message === "relay_accepted",
    };
  }

  function outboxLabel(state) {
    if (state === "relay_accepted") return "Accepted by relay";
    if (state === "queued") return "Queued";
    if (state === "retrying") return "Retrying";
    if (state === "failed" || state === "dead_letter") return "Failed";
    if (state === "dismissed") return "Dismissed";
    return state ? state.replace(/_/g, " ") : "Unknown";
  }

  function stageLabel(value) {
    const words = {
      published: "Accepted by relay",
      push_trigger_accepted: "Push trigger accepted by relay",
      relay_accepted: "Accepted by relay",
      failed: "Failed",
      dead_letter: "Failed",
      queued: "Queued",
      retrying: "Retrying",
      not_submitted: "Not submitted",
      prepared: "Prepared",
      accepted_pending: "Accepted, pending",
      rejected: "Rejected",
      completion_unknown: "Completion unknown",
      unknown: "Unknown",
      not_required: "Not required",
      not_attempted: "Not attempted",
      token_unavailable: "Push token unavailable",
      pending: "Pending",
      publication_attempted: "Publication attempted",
      expired: "Expired",
      unobservable: "Unobservable",
      terminal_failure: "Terminal failure",
    };
    return words[value] || String(value).replace(/_/g, " ");
  }

  function transportProjects(payload) {
    const projects = payload && Array.isArray(payload.projects) ? payload.projects : [];
    const contract = (payload && payload.contract) || "";
    return projects.map((project) => {
      if (
        Array.isArray(project.latestDeliveries) ||
        contract === "watchdog-transport-evidence-v1"
      ) {
        const deliveries = project.latestDeliveries || [];
        return {
          projectId: project.projectId,
          contract: "evidence",
          sampleStatus: "",
          channels: deliveries.map((row) => ({
            name: row.destination || "destination",
            health: row.state === "relay_accepted" ? "historical" : row.state || "unknown",
            reason: "",
            lastMessageAt: null,
            lastPushAt: null,
            lastConfirmedAt: null,
            historicalState: row.state || "",
            messageState: row.messageState || "",
            pushState: row.pushState || "",
            updatedAt: row.updatedAt || 0,
          })),
          emptyHistorical: deliveries.length === 0,
        };
      }
      const transports = project.transports || {};
      const channels = Object.keys(transports).map((name) => {
        const row = transports[name] || {};
        return {
          name: name,
          health: row.health || "unverified",
          reason: row.reason || "",
          lastMessageAt: row.lastAcceptedMessageAt || null,
          lastPushAt: row.lastAcceptedPushAt || null,
          lastConfirmedAt: row.lastConfirmedAt || null,
          historicalState: "",
          messageState: "",
          pushState: "",
          updatedAt: project.observedAt || 0,
        };
      });
      return {
        projectId: project.projectId,
        contract: "health",
        sampleStatus: project.sampleStatus || "unverified",
        channels: channels,
        emptyHistorical: false,
      };
    });
  }

  function feedStateLabel(value) {
    if (value === "fresh") return "Current";
    if (value === "cached") return "Cached";
    if (value === "unavailable") return "Unavailable";
    if (value === "stale") return "Stale";
    if (value === "partial") return "Incomplete";
    return value ? String(value).replace(/_/g, " ") : "Unknown";
  }

  function healthLabel(value) {
    if (value === "healthy") return "Healthy";
    if (value === "degraded") return "Impaired";
    if (value === "failing") return "Impaired";
    if (value === "disabled") return "Disabled";
    if (value === "unverified") return "Unknown";
    if (value === "historical") return "Historical acceptance";
    if (value === "relay_accepted") return "Accepted by relay";
    return value ? String(value).replace(/_/g, " ") : "Unknown";
  }

  function healthKind(value) {
    if (value === "healthy" || value === "relay_accepted" || value === "historical") return "ok";
    if (value === "failing") return "bad";
    if (value === "degraded" || value === "unverified" || value === "stale") return "warn";
    if (value === "disabled") return "plain";
    return "";
  }

  document.watchdogLogic = {
    ATTENTION_RANK: ATTENTION_RANK,
    emptyEvidence: emptyEvidence,
    applyEvidence: applyEvidence,
    evidenceCurrent: evidenceCurrent,
    evidenceKnown: evidenceKnown,
    availabilityOf: availabilityOf,
    coverageOf: coverageOf,
    coverageGap: coverageGap,
    uptimeCoverage: uptimeCoverage,
    uptimeCaption: uptimeCaption,
    countSummary: countSummary,
    reportedCount: reportedCount,
    attentionItem: attentionItem,
    attentionLabel: attentionLabel,
    sortAttention: sortAttention,
    dedupeAttention: dedupeAttention,
    timelineSpan: timelineSpan,
    preferredTimelineRange: preferredTimelineRange,
    deliveryStage: deliveryStage,
    outboxLabel: outboxLabel,
    stageLabel: stageLabel,
    transportProjects: transportProjects,
    feedStateLabel: feedStateLabel,
    healthLabel: healthLabel,
    healthKind: healthKind,
  };
})();
