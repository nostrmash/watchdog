import type { ManageState, Project } from "./types";
import { readCatalogLayer } from "../api/contracts";
import {
  fetchCatalog,
  fetchCredentials,
  fetchInstallation,
  fetchOnboarding,
  fetchRevisions,
  OperatorAuthError,
  OperatorReadError,
} from "../query/fetchers";
import { queryClient } from "../query/client";
import { operatorKeys } from "../query/keys";
import * as L from "../model/model";
import { currentGeneration, currentSession, state, update } from "./operator";
import { captureSessionOp, sessionOpCurrent } from "./session-op";
import { mark } from "./evidence";
import { signOut } from "./store";

function expireIfUnauthorized(op: ReturnType<typeof captureSessionOp>, error: unknown) {
  if (!sessionOpCurrent(op)) return false;
  if (!(error instanceof OperatorAuthError)) return false;
  if (error.status === 401) {
    signOut("That token was not accepted. Paste OPERATOR_TOKEN or STATUS_READ_TOKEN again.");
    return true;
  }
  if (error.code === "not_configured") {
    signOut("No operator or read token is configured on this server.");
    return true;
  }
  return false;
}

function stillCurrent(generation: number, session: string) {
  return generation === currentGeneration() && session === currentSession();
}

export function alertProjects() {
  const layer =
    state.manage.layer && Array.isArray(state.manage.layer.projects)
      ? state.manage.layer.projects
      : [];
  const seen: Record<string, boolean> = {};
  const projects: Project[] = [];
  for (const project of layer) {
    seen[project.id] = true;
    projects.push(project);
  }
  const overview = (state.overview && state.overview.projects) || [];
  for (const project of overview) {
    if (!seen[project.id]) projects.push(project);
  }
  return projects;
}

/* The catalog, its revisions and the credential list. A failed read keeps
     what is held and marks it, so a route is never shown as absent because
     a request failed. */
export async function loadManage() {
  const op = captureSessionOp();
  const generation = currentGeneration();
  const session = currentSession();
  try {
    const [catalog, revisions, credentials] = await Promise.all([
      queryClient.fetchQuery({
        queryKey: operatorKeys.catalog(session),
        queryFn: ({ signal }) => fetchCatalog(op.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.revisions(session),
        queryFn: ({ signal }) => fetchRevisions(op.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.credentials(session),
        queryFn: ({ signal }) => fetchCredentials(op.token, signal),
        staleTime: 0,
      }),
    ]);
    if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
    /* A server that has not saved a catalog yet answers with no revision.
         That is a read that succeeded. A saved document without its
         collections is not an empty catalog. */
    let layer: ManageState["layer"] = null;
    const catalogLayer = readCatalogLayer(catalog.revision, catalog.document);
    const documentOk = catalogLayer.kind !== "malformed";
    if (catalogLayer.kind === "present") layer = catalogLayer.document as ManageState["layer"];
    if (!documentOk) {
      mark("catalog", false);
      update((draft) => {
        draft.manage.error = "invalid_response";
      });
    } else {
      mark("catalog", true);
      const latest = typeof catalog.revision === "number" ? catalog.revision : null;
      update((draft) => {
        draft.manage.catalogKnown = true;
        draft.manage.observedRevision = latest;
        draft.manage.observedLayer = layer;
        draft.manage.error = "";
        if (draft.manage.conflict && draft.manage.conflict.reviewedRevision !== latest) {
          draft.manage.conflict = {
            ...draft.manage.conflict,
            observedRevision: latest,
            stale: true,
          };
          draft.manage.note =
            "The catalog changed again while the overwrite confirmation was open. Review the newly observed revision before overwriting.";
          draft.manage.noteKind = "bad";
        }
        const holding =
          draft.manage.dirty || draft.settingsFormOpen || Boolean(draft.manage.editingRoute);
        /* An open or dirty form keeps its base revision. Polling may
           observe a newer catalog, but it must not advance the revision
           the pending write will send. */
        if (!holding) {
          draft.manage.revision = latest;
          draft.manage.baseRevision = latest;
          draft.manage.layer = layer;
          draft.manage.catalogChanged = false;
        } else {
          if (draft.manage.baseRevision == null) draft.manage.baseRevision = draft.manage.revision;
          if (!draft.manage.layer) draft.manage.layer = layer;
          draft.manage.catalogChanged =
            draft.manage.baseRevision !== latest || draft.manage.revision !== latest;
        }
        draft.manage.revisions = revisions.revisions;
        draft.manage.credentialsKnown = true;
        draft.manage.credentials = credentials.credentials;
      });
    }
    if (!documentOk) {
      update((draft) => {
        draft.manage.revisions = revisions.revisions;
        draft.manage.credentialsKnown = true;
        draft.manage.credentials = credentials.credentials;
      });
    }
  } catch (error) {
    if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
    if (expireIfUnauthorized(op, error)) return;
    mark("catalog", false);
    update((draft) => {
      draft.manage.credentialsKnown = false;
      draft.manage.error = error instanceof OperatorReadError ? error.code : "catalog_unavailable";
    });
  }
}

/* One onboarding read per project, four at a time. Each project keeps its
     own evidence, so one slow or failed project does not decide the others. */
export async function loadAlertReadiness() {
  if (!state.token || !state.operator || state.readinessLoading) return;
  const projects = alertProjects();
  if (projects.length === 0) return;
  const op = captureSessionOp();
  const generation = currentGeneration();
  const session = currentSession();
  update((draft) => {
    draft.readinessLoading = true;
    for (const project of projects) {
      if (!draft.readiness[project.id]) {
        draft.readiness[project.id] = { evidence: L.emptyEvidence(), data: null };
      }
    }
  });
  const queue = projects.slice();
  const worker = async () => {
    while (queue.length) {
      const project = queue.shift();
      if (!project) break;
      if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
      const slot = state.readiness[project.id] || { evidence: L.emptyEvidence(), data: null };
      let onboarding = null;
      try {
        onboarding = await queryClient.fetchQuery({
          queryKey: operatorKeys.onboarding(session, project.id),
          queryFn: ({ signal }) => fetchOnboarding(op.token, project.id, signal),
          staleTime: 0,
        });
      } catch (error) {
        if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
        if (expireIfUnauthorized(op, error)) return;
        /* A failed project read keeps the last known onboarding evidence. */
      }
      if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
      const ok = Boolean(onboarding);
      update((draft) => {
        draft.readiness[project.id] = {
          evidence: L.applyEvidence(slot.evidence, { ok }, Date.now()),
          data: ok ? onboarding : slot.data,
        };
      });
    }
  };
  try {
    await Promise.all([worker(), worker(), worker(), worker()]);
  } finally {
    if (stillCurrent(generation, session) && sessionOpCurrent(op)) {
      update((draft) => {
        draft.readinessLoading = false;
      });
    }
  }
}

export async function loadInstallation() {
  if (!state.token || !state.operator || state.installationLoading) return;
  const op = captureSessionOp();
  const generation = currentGeneration();
  const session = currentSession();
  update((draft) => {
    draft.installationLoading = true;
  });
  try {
    const installation = await queryClient.fetchQuery({
      queryKey: operatorKeys.installation(session),
      queryFn: ({ signal }) => fetchInstallation(op.token, signal),
      staleTime: 0,
    });
    if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
    mark("installation", true);
    update((draft) => {
      draft.installation = installation;
      draft.installationError = "";
    });
  } catch (error) {
    if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
    if (expireIfUnauthorized(op, error)) return;
    mark("installation", false);
    update((draft) => {
      draft.installationError =
        error instanceof OperatorReadError || error instanceof OperatorAuthError
          ? error.code
          : "unavailable";
    });
  }
  if (!stillCurrent(generation, session) || !sessionOpCurrent(op)) return;
  update((draft) => {
    draft.installationLoading = false;
  });
}
