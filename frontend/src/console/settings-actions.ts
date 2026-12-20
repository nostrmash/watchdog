import type { AlertRoute, Monitor, Project } from "./types";
import { fetchHistory, OperatorAuthError, OperatorReadError } from "../query/fetchers";
import { queryClient } from "../query/client";
import { operatorKeys } from "../query/keys";
import { clock, explain } from "../ui/core";
import type { MonitorFormValues } from "../forms/schemas";
import { api, askConfirm, refresh, signOut, state, update } from "./store";
import { loadInstallation, loadManage } from "./settings-data";
import { captureSessionOp, sessionOpCurrent, type SessionOp } from "./session-op";
import * as server from "../query/server";

export function manageProblem(key: string, raw: string) {
  const text = (raw || "").trim();
  if (!text) return "";
  if (key === "monitorId" && !/^[a-z][a-z0-9-]{0,63}$/.test(text)) {
    return "A monitor id starts with a letter and then uses lowercase letters, digits and hyphens.";
  }
  if (key === "monitorUrl" && text.indexOf("https:" + "//") !== 0) {
    return "The address has to use HTTPS.";
  }
  if (key === "monitorInterval") {
    const parsed = Number(text);
    if (!Number.isFinite(parsed) || parsed < 60 || parsed > 86400) {
      return "The interval is 60 to 86400 seconds.";
    }
  }
  if (key === "monitorFailure" || key === "monitorRecovery") {
    const parsed = Number(text);
    if (!Number.isFinite(parsed) || parsed < 1 || parsed > 10) {
      return "Enter a whole number from 1 to 10.";
    }
  }
  return "";
}

function stillCurrent(op: SessionOp) {
  return sessionOpCurrent(op);
}

export function holdCatalogBase() {
  update((draft) => {
    if (draft.manage.baseRevision == null) {
      draft.manage.baseRevision = draft.manage.revision;
    }
    if (draft.manage.revision == null) {
      draft.manage.revision = draft.manage.observedRevision;
    }
  });
}

export function releaseCatalogBase() {
  update((draft) => {
    if (draft.manage.dirty || draft.settingsFormOpen || draft.manage.editingRoute) return;
    draft.manage.baseRevision = draft.manage.observedRevision ?? draft.manage.revision;
    draft.manage.revision = draft.manage.baseRevision;
    if (draft.manage.observedLayer) draft.manage.layer = draft.manage.observedLayer;
    draft.manage.catalogChanged = false;
    draft.manage.conflict = null;
  });
}

function writeRevision() {
  if (
    !state.manage.catalogKnown &&
    state.manage.revision == null &&
    state.manage.baseRevision == null
  ) {
    return undefined;
  }
  if (state.manage.dirty || state.settingsFormOpen || state.manage.editingRoute) {
    return state.manage.baseRevision ?? state.manage.revision;
  }
  return state.manage.observedRevision ?? state.manage.revision;
}

function authFailed(op: SessionOp, status: number, error: unknown) {
  if (!stillCurrent(op)) return true;
  if (status === 401) {
    signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
    return true;
  }
  if (status === 503 && error === "not_configured") {
    signOut("No operator or read token is configured on this server.");
    return true;
  }
  return false;
}

export async function operatorWrite(
  path: string,
  body?: Record<string, unknown>,
  expectedRevision?: number | null,
) {
  const op = captureSessionOp();
  const revision = expectedRevision === undefined ? writeRevision() : expectedRevision;
  if (revision === undefined) {
    return {
      status: 0,
      ok: false,
      data: { error: "catalog_revision_unknown" },
      invalid: false,
    };
  }
  update((draft) => {
    draft.manage.dirty = true;
    if (draft.manage.baseRevision == null) draft.manage.baseRevision = revision;
  });
  const result = await api(path, {
    method: "POST",
    token: op.token,
    signal: op.signal,
    body: Object.assign({ expectedRevision: revision }, body || {}),
  });
  if (!stillCurrent(op)) return result;
  if (authFailed(op, result.status, result.data.error)) return result;
  if (result.status === 409) {
    await loadManage(op);
    if (!stillCurrent(op)) return result;
    update((draft) => {
      draft.manage.dirty = true;
      draft.manage.catalogChanged = true;
      draft.manage.note =
        "The catalog changed while this write was in progress. Your draft is kept. Reload the latest catalog, or confirm an overwrite of the newer revision.";
      draft.manage.noteKind = "bad";
    });
    return result;
  }
  if (result.ok && result.data && typeof result.data.revision === "number") {
    const next = result.data.revision;
    update((draft) => {
      draft.manage.revision = next;
      draft.manage.baseRevision = next;
      draft.manage.observedRevision = next;
      draft.manage.catalogChanged = false;
      draft.manage.conflict = null;
    });
  }
  return result;
}

export async function manageChange(
  path: string,
  body: Record<string, unknown> | undefined,
  done: string,
  after?: (data: Record<string, unknown>) => void,
  pinnedRevision?: number | null,
) {
  if (state.acting) return;
  const op = captureSessionOp();
  const expected = pinnedRevision === undefined ? writeRevision() : pinnedRevision;
  if (expected === undefined) {
    update((draft) => {
      draft.manage.note =
        "The catalog revision is not known. Reload the catalog before saving a change.";
      draft.manage.noteKind = "bad";
    });
    return false;
  }
  update((draft) => {
    draft.acting = true;
    draft.manage.note = "";
    draft.manage.conflict = null;
  });
  let ok = false;
  try {
    const result = await operatorWrite(path, body, expected);
    if (!stillCurrent(op)) return false;
    ok = result.ok;
    if (result.status === 401) {
      return false;
    } else if (result.status === 409) {
      update((draft) => {
        draft.manage.conflict = {
          path,
          body: body || {},
          done,
          expectedRevision: expected ?? null,
          observedRevision: draft.manage.observedRevision,
          reviewedRevision: draft.manage.observedRevision,
          session: op.session,
          stale: false,
          after,
        };
      });
    } else if (result.ok) {
      update((draft) => {
        draft.manage.note = done;
        draft.manage.noteKind = "ok";
        draft.manage.dirty = Boolean(draft.settingsFormOpen || draft.manage.editingRoute);
      });
      if (after) after(result.data || {});
    } else if (result.invalid) {
      update((draft) => {
        draft.manage.note =
          "The acknowledgement could not be read. The change may already have been saved. The catalog will be re-read.";
        draft.manage.noteKind = "bad";
      });
      await loadManage(op);
    } else if (!state.manage.note) {
      update((draft) => {
        draft.manage.note =
          typeof result.data.error === "string" ? result.data.error : "The change was rejected.";
        draft.manage.noteKind = "bad";
      });
    }
  } catch {
    if (!stillCurrent(op)) return false;
    update((draft) => {
      draft.manage.note =
        "The server could not be reached. The change may already have been saved. The catalog will be re-read.";
      draft.manage.noteKind = "bad";
    });
    await loadManage(op);
  }
  if (!stillCurrent(op)) return false;
  try {
    await refresh(false);
    if (path === "/v1/operator/settings") await loadInstallation(op);
  } finally {
    if (stillCurrent(op)) {
      update((draft) => {
        draft.acting = false;
      });
    }
  }
  return stillCurrent(op) ? ok : false;
}

export function reloadConflictCatalog() {
  update((draft) => {
    if (draft.manage.observedLayer) draft.manage.layer = draft.manage.observedLayer;
    draft.manage.revision = draft.manage.observedRevision;
    draft.manage.baseRevision = draft.manage.observedRevision;
    draft.manage.catalogChanged = false;
    draft.manage.conflict = null;
    draft.manage.dirty = false;
    draft.manage.note =
      "The latest catalog was loaded. Unsaved changes from the earlier revision were discarded.";
    draft.manage.noteKind = "warn";
    draft.settingsFormOpen = false;
    draft.manage.editingRoute = "";
  });
}

export function confirmConflictOverwrite() {
  const held = state.manage.conflict;
  if (!held) return;
  const pending = {
    path: held.path,
    body: { ...held.body },
    done: held.done,
    expectedRevision: held.expectedRevision,
    observedRevision: held.observedRevision,
    reviewedRevision: held.reviewedRevision,
    session: held.session,
    stale: held.stale,
    after: held.after,
  };
  const op = captureSessionOp();
  if (pending.session !== op.session) return;
  const latest = server.catalogRevision();
  const catalogRead = server.evidence().catalog;
  if (!catalogRead.ok || catalogRead.stale || catalogRead.failed) {
    update((draft) => {
      draft.manage.note =
        "The latest catalog could not be confirmed. Reload the catalog before overwriting.";
      draft.manage.noteKind = "bad";
    });
    return;
  }
  if (pending.stale || pending.reviewedRevision !== latest) {
    update((draft) => {
      if (!draft.manage.conflict) return;
      draft.manage.conflict = {
        ...draft.manage.conflict,
        observedRevision: latest,
        stale: true,
      };
      draft.manage.note =
        "The catalog changed again while the overwrite confirmation was open. Review the newly observed revision before overwriting.";
      draft.manage.noteKind = "bad";
    });
    return;
  }
  const reviewed = pending.reviewedRevision;
  update((draft) => {
    draft.manage.note = "";
  });
  askConfirm(
    "Overwrite the reviewed catalog?",
    "Another change is already stored as revision " +
      String(reviewed ?? "unknown") +
      ". Overwriting sends your earlier draft against that exact reviewed revision.",
    "Overwrite reviewed revision",
    () => {
      if (!sessionOpCurrent(op)) return;
      const catalogRead = server.evidence().catalog;
      if (
        !state.manage.conflict ||
        state.manage.conflict.reviewedRevision !== reviewed ||
        server.catalogRevision() !== reviewed ||
        !catalogRead.ok ||
        catalogRead.stale ||
        catalogRead.failed
      ) {
        update((draft) => {
          if (!draft.manage.conflict) return;
          draft.manage.conflict = {
            ...draft.manage.conflict,
            observedRevision: server.catalogRevision(),
            stale: true,
          };
        });
        return;
      }
      update((draft) => {
        draft.manage.revision = reviewed;
        draft.manage.baseRevision = reviewed;
        draft.manage.conflict = null;
      });
      void manageChange(pending.path, pending.body, pending.done, pending.after, reviewed);
    },
  );
}

export function reviewLatestConflict() {
  const catalogRead = server.evidence().catalog;
  const latest = server.catalogRevision();
  if (!catalogRead.ok || catalogRead.stale || catalogRead.failed) {
    update((draft) => {
      draft.manage.note =
        "The latest catalog could not be confirmed. Reload the catalog before reviewing this conflict.";
      draft.manage.noteKind = "bad";
    });
    return;
  }
  update((draft) => {
    if (!draft.manage.conflict) return;
    draft.manage.conflict = {
      ...draft.manage.conflict,
      observedRevision: latest,
      reviewedRevision: latest,
      stale: false,
    };
    draft.manage.observedRevision = latest;
    draft.manage.note = "";
  });
}

export function rosterKeys() {
  return (state.manage.draft.roster || "")
    .split(/\s+/)
    .map((item) => item.trim())
    .filter(Boolean);
}

export function rosterNote(action: string, data: Record<string, unknown>) {
  const phase = typeof data.phase === "string" ? data.phase : "";
  if (action === "prepare" && phase === "pending") {
    return "A new conversation is prepared. The current conversation stays active. Send the qualification message before commit.";
  }
  if (action === "test" && phase === "qualified") {
    return "The qualification message was sent to the new roster. The current conversation stays active.";
  }
  if (action === "commit" && phase === "committed") {
    return "The new conversation is active. The previous conversation and its messages stay. A removed account keeps messages it already decrypted.";
  }
  if (action === "cancel" && phase === "cancelled") {
    return "The transition was cancelled. The current conversation stays active.";
  }
  if (data && data.error === "recipient_device_absent") {
    return "The authority has no device package for that roster. No conversation was opened.";
  }
  return typeof data.error === "string" && data.error
    ? data.error
    : "The roster transition was refused.";
}

export async function changeRoster(action: string) {
  if (state.acting) return;
  const op = captureSessionOp();
  update((draft) => {
    draft.acting = true;
    draft.manage.note = "";
    draft.manage.noteKind = "bad";
  });
  try {
    const result = await api("/v1/diagnostics/marmot/onboard", {
      method: "POST",
      token: op.token,
      signal: op.signal,
      body: {
        projectId: (state.manage.draft.routeProject || "").trim(),
        operationId: (state.manage.draft.rosterOperation || "").trim(),
        rosterTransition: action,
        roster: rosterKeys(),
        targetGroup: state.manage.rosterTarget || "",
      },
    });
    if (!stillCurrent(op)) return;
    const data = result.data || {};
    if (authFailed(op, result.status, data.error)) return;
    update((draft) => {
      if (result.ok) {
        const target = data.targetGroup || data.groupIdHex || "";
        if (typeof data.phase === "string") draft.manage.rosterPhase = data.phase;
        if (typeof target === "string" && target) draft.manage.rosterTarget = target;
        if (Array.isArray(data.targetRoster) && data.targetRoster.length > 0) {
          draft.manage.draft.roster = data.targetRoster.join("\n");
        }
        draft.manage.noteKind = "ok";
      }
      draft.manage.note = rosterNote(action, data);
    });
  } catch {
    if (!stillCurrent(op)) return;
    update((draft) => {
      draft.manage.note =
        "The server could not be reached. The conversation change may already have been applied.";
    });
  }
  if (!stillCurrent(op)) return;
  update((draft) => {
    draft.acting = false;
  });
}

export function projectIds() {
  const seen: Record<string, boolean> = {};
  const ids: string[] = [];
  const add = (id: string) => {
    if (typeof id !== "string" || !id || seen[id]) return;
    seen[id] = true;
    ids.push(id);
  };
  const layer = server.manageLayer();
  if (layer && Array.isArray(layer.projects)) {
    for (const project of layer.projects) add(project && project.id);
  }
  if (server.overview() && Array.isArray(server.overview()?.projects)) {
    for (const project of server.overview()?.projects || []) add(project && project.id);
  }
  return ids;
}

export async function showHistory(id: string) {
  const name = (id || "").trim();
  if (!name || state.acting) return;
  const op = captureSessionOp();
  try {
    const history = await queryClient.fetchQuery({
      queryKey: operatorKeys.history(op.session, name),
      queryFn: ({ signal }) => fetchHistory(op.token, name, undefined, signal),
      staleTime: 0,
    });
    if (!stillCurrent(op)) return;
    const checks = history.checks;
    update((draft) => {
      draft.manage.archiveText =
        checks.length === 0
          ? "No checks are stored for " + name + "."
          : checks
              .map(
                (check) =>
                  clock(check.at) +
                  " " +
                  (check.status || "unknown") +
                  (check.errorClass ? " (" + check.errorClass + ")" : ""),
              )
              .join(". ") + ".";
    });
  } catch (error) {
    if (!stillCurrent(op)) return;
    if (
      (error instanceof OperatorAuthError && error.status === 401) ||
      (error instanceof OperatorReadError && error.status === 401)
    ) {
      authFailed(op, 401, "unauthorized");
      return;
    }
    update((draft) => {
      draft.manage.archiveText =
        error instanceof OperatorReadError && error.status === 404
          ? "No stored history for " + name + "."
          : "History for " + name + " could not be read.";
    });
  }
}

export function monitorPaused(id: string) {
  const layer = server.manageLayer() || {};
  const paused = Array.isArray(layer.paused) ? layer.paused : [];
  if (paused.indexOf(id) !== -1) return true;
  const overview = server.overview()?.monitors || [];
  const live = overview.find((monitor) => monitor.id === id);
  return live ? live.enabled === false : false;
}

export function monitorCheckBody(values: MonitorFormValues) {
  const number = (value: string, fallback: number) => {
    const parsed = Number(value.trim());
    return Number.isFinite(parsed) ? Math.trunc(parsed) : fallback;
  };
  return {
    id: values.monitorId.trim(),
    project: values.monitorProject.trim(),
    name: values.monitorName.trim(),
    url: values.monitorUrl.trim(),
    kind: values.monitorKind.trim() || "http",
    address: values.monitorAddress.trim(),
    predicate: values.monitorPredicate.trim(),
    predicateEquals: values.monitorEquals.trim(),
    bodyContains: values.monitorBody.trim(),
    expectedStatus: number(values.monitorStatus, 200),
    maxLatencyMs: number(values.monitorLatency, 0),
    recordType: values.monitorRecord.trim() || "A",
    expected: values.monitorExpected.trim(),
    warnDays: number(values.monitorWarn, 14),
    sha256: values.monitorSha.trim(),
    secret: values.monitorSecret.trim(),
    routingProfile: values.monitorProfile.trim(),
    hubName: values.monitorHub.trim(),
    hubRegion: values.monitorRegion.trim(),
    intervalSeconds: number(values.monitorInterval, 60),
    failureThreshold: number(values.monitorFailure, 2),
    recoveryThreshold: number(values.monitorRecovery, 2),
    thresholdsSet: true,
    severity: values.monitorSeverity,
    public: values.monitorPublic,
  };
}

export function monitorDraftBody() {
  const draft = state.manage.draft;
  const number = (key: string, fallback: number) => {
    const parsed = Number((draft[key] || "").trim());
    return Number.isFinite(parsed) ? Math.trunc(parsed) : fallback;
  };
  return {
    id: (draft.monitorId || "").trim(),
    project: (draft.monitorProject || "").trim(),
    name: (draft.monitorName || "").trim(),
    url: (draft.monitorUrl || "").trim(),
    kind: (draft.monitorKind || "http").trim(),
    address: (draft.monitorAddress || "").trim(),
    predicate: (draft.monitorPredicate || "").trim(),
    predicateEquals: (draft.monitorEquals || "").trim(),
    bodyContains: (draft.monitorBody || "").trim(),
    expectedStatus: number("monitorStatus", 200),
    maxLatencyMs: number("monitorLatency", 0),
    recordType: (draft.monitorRecord || "A").trim(),
    expected: (draft.monitorExpected || "").trim(),
    warnDays: number("monitorWarn", 14),
    sha256: (draft.monitorSha || "").trim(),
    secret: (draft.monitorSecret || "").trim(),
    routingProfile: (draft.monitorProfile || "").trim(),
    hubName: (draft.monitorHub || "").trim(),
    hubRegion: (draft.monitorRegion || "").trim(),
    intervalSeconds: number("monitorInterval", 60),
    failureThreshold: number("monitorFailure", 2),
    recoveryThreshold: number("monitorRecovery", 2),
    thresholdsSet: true,
    severity: (draft.monitorSeverity || "critical").trim(),
    public: draft.monitorPublic === "yes",
  };
}

export function closeMonitorForm() {
  update((draft) => {
    for (const key of Object.keys(draft.manage.draft)) {
      if (key.indexOf("monitor") === 0) delete draft.manage.draft[key];
    }
    draft.manage.fieldErrors = {};
    draft.manage.tried = null;
    draft.settingsFormOpen = false;
    if (!draft.manage.editingRoute) {
      draft.manage.dirty = false;
      draft.manage.baseRevision = draft.manage.observedRevision ?? draft.manage.revision;
      draft.manage.revision = draft.manage.baseRevision;
      if (draft.manage.observedLayer) draft.manage.layer = draft.manage.observedLayer;
      draft.manage.catalogChanged = false;
    }
  });
}

export function fillMonitor(monitor: Monitor) {
  closeMonitorForm();
  holdCatalogBase();
  update((draft) => {
    Object.assign(draft.manage.draft, {
      monitorEditing: monitor.id || "",
      monitorId: monitor.id || "",
      monitorProject: monitor.project || "",
      monitorName: monitor.name || "",
      monitorKind: monitor.kind || "http",
      monitorUrl: monitor.url || "",
      monitorAddress: monitor.address || "",
      monitorPredicate: monitor.predicate || "",
      monitorEquals: monitor.predicateEquals || "",
      monitorBody: monitor.bodyContains || "",
      monitorStatus: String(monitor.expectedStatus || 200),
      monitorLatency: String(monitor.maxLatencyMs || 0),
      monitorRecord: monitor.recordType || "A",
      monitorExpected: monitor.expected || "",
      monitorWarn: String(monitor.warnDays || 14),
      monitorSha: monitor.sha256 || "",
      monitorProfile: monitor.routingProfile || "",
      monitorHub: monitor.hubName || "",
      monitorRegion: monitor.hubRegion || "",
      monitorInterval: String(monitor.intervalSeconds || 60),
      monitorFailure: String(monitor.failureThreshold || 2),
      monitorRecovery: String(monitor.recoveryThreshold || 2),
      monitorSeverity: monitor.severity || "critical",
      monitorPublic: monitor.public ? "yes" : "",
      monitorSecret: "",
    });
    draft.settingsFormOpen = true;
    draft.manage.note = "";
    draft.focusReturn = "manage:monitorName";
  });
}

export async function tryMonitor(values?: MonitorFormValues) {
  if (state.manage.trying) return;
  const op = captureSessionOp();
  update((draft) => {
    draft.manage.trying = true;
    draft.manage.tried = null;
  });
  try {
    const result = await api("/v1/operator/monitors/try", {
      method: "POST",
      token: op.token,
      signal: op.signal,
      body: values ? monitorCheckBody(values) : monitorDraftBody(),
    });
    if (!stillCurrent(op)) return;
    if (authFailed(op, result.status, result.data.error)) return;
    update((draft) => {
      draft.manage.tried = result.ok
        ? [
            result.data && result.data.status === "healthy" ? "ok" : "warn",
            "This check ran once and was not saved. Result: " +
              ((result.data && result.data.status) || "unknown") +
              ".",
          ]
        : ["bad", explain((result.data && result.data.error) || "The check was not tried.")];
    });
  } catch {
    if (!stillCurrent(op)) return;
    update((draft) => {
      draft.manage.tried = [
        "bad",
        "The server could not be reached. The check may still have run.",
      ];
    });
  }
  if (!stillCurrent(op)) return;
  update((draft) => {
    draft.manage.trying = false;
  });
}

export function saveMonitor(existing: boolean) {
  const draft = state.manage.draft;
  const body = monitorDraftBody();
  const errors: Record<string, string> = {};
  if (!body.id) errors.monitorId = "Enter a monitor id.";
  if (!body.name) errors.monitorName = "Enter a monitor name.";
  if (!body.project) errors.monitorProject = "Choose a project.";
  for (const key of [
    "monitorId",
    "monitorUrl",
    "monitorInterval",
    "monitorFailure",
    "monitorRecovery",
  ]) {
    const problem = manageProblem(key, draft[key] || "");
    if (problem) errors[key] = problem;
  }
  if (Object.keys(errors).length) {
    update((draft) => {
      draft.manage.fieldErrors = errors;
      draft.manage.note = "Fix the marked fields. Nothing was saved.";
      draft.manage.noteKind = "bad";
      draft.focusReturn = "manage:" + Object.keys(errors)[0];
    });
    return;
  }
  update((draft) => {
    draft.manage.fieldErrors = {};
  });
  manageChange(
    existing ? "/v1/operator/monitors/edit" : "/v1/operator/monitors",
    body,
    "Monitor saved.",
    closeMonitorForm,
  );
}

export function editRoute(project: Project, route: AlertRoute) {
  const recipients = Array.isArray(route.emailRecipients) ? route.emailRecipients : [];
  holdCatalogBase();
  update((draft) => {
    Object.assign(draft.manage.draft, {
      routeProject: project.id,
      recipient: route.recipient || "",
      group: route.conversation === "group" ? "yes" : "",
      groupName: route.groupName || "",
      webhookUrl: route.webhookUrl || "",
      telegramCredential: route.telegramCredential || "",
      telegramChat: route.telegramChat || "",
      emailCredential: route.emailCredential || "",
      emailRecipients: recipients.join(", "),
      roster: "",
      rosterOperation: "",
    });
    draft.manage.editingRoute = project.id;
    draft.manage.rosterPhase = "";
    draft.manage.rosterTarget = "";
    draft.manage.fieldErrors = {};
    draft.manage.note = "";
    draft.focusReturn = "manage:recipient";
  });
}
