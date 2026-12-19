import type { ManageState, Project } from "./types";
import { readCatalogDocument } from "../api/contracts";
import {
  fetchCatalog,
  fetchCredentials,
  fetchInstallation,
  fetchOnboarding,
  fetchRevisions,
  OperatorReadError,
} from "../query/fetchers";
import { queryClient } from "../query/client";
import { operatorKeys } from "../query/keys";
import * as L from "../model/model";
import { currentGeneration, currentSession, state, update } from "./operator";
import { mark } from "./evidence";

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
  const generation = currentGeneration();
  const session = currentSession();
  try {
    const [catalog, revisions, credentials] = await Promise.all([
      queryClient.fetchQuery({
        queryKey: operatorKeys.catalog(session),
        queryFn: ({ signal }) => fetchCatalog(state.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.revisions(session),
        queryFn: ({ signal }) => fetchRevisions(state.token, signal),
        staleTime: 0,
      }),
      queryClient.fetchQuery({
        queryKey: operatorKeys.credentials(session),
        queryFn: ({ signal }) => fetchCredentials(state.token, signal),
        staleTime: 0,
      }),
    ]);
    if (!stillCurrent(generation, session)) return;
    /* A server that has not saved a catalog yet answers with no revision.
         That is a read that succeeded. A saved document without its
         collections is not an empty catalog. */
    let layer: ManageState["layer"] = null;
    let documentOk = true;
    if (typeof catalog.document === "string" && catalog.document) {
      const parsed = readCatalogDocument(catalog.document);
      if (!parsed) documentOk = false;
      else layer = parsed as ManageState["layer"];
    }
    if (!documentOk) {
      mark("catalog", false);
      update((draft) => {
        draft.manage.error = "invalid_response";
      });
    } else {
      mark("catalog", true);
      update((draft) => {
        draft.manage.revision = typeof catalog.revision === "number" ? catalog.revision : null;
        draft.manage.error = "";
        /* An open form keeps the operator's unsaved draft. The catalog
           revision still updates so a later save can detect a conflict. */
        if (!draft.manage.dirty && !draft.settingsFormOpen && !draft.manage.editingRoute) {
          draft.manage.layer = layer;
        } else if (!draft.manage.layer) {
          draft.manage.layer = layer;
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
    if (!stillCurrent(generation, session)) return;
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
      if (!stillCurrent(generation, session)) return;
      const slot = state.readiness[project.id] || { evidence: L.emptyEvidence(), data: null };
      let onboarding = null;
      try {
        onboarding = await queryClient.fetchQuery({
          queryKey: operatorKeys.onboarding(session, project.id),
          queryFn: ({ signal }) => fetchOnboarding(state.token, project.id, signal),
          staleTime: 0,
        });
      } catch {
        /* A failed project read keeps the last known onboarding evidence. */
      }
      if (!stillCurrent(generation, session)) return;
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
    if (stillCurrent(generation, session)) {
      update((draft) => {
        draft.readinessLoading = false;
      });
    }
  }
}

export async function loadInstallation() {
  if (!state.token || !state.operator || state.installationLoading) return;
  const generation = currentGeneration();
  const session = currentSession();
  update((draft) => {
    draft.installationLoading = true;
  });
  try {
    const installation = await queryClient.fetchQuery({
      queryKey: operatorKeys.installation(session),
      queryFn: ({ signal }) => fetchInstallation(state.token, signal),
      staleTime: 0,
    });
    if (!stillCurrent(generation, session)) return;
    mark("installation", true);
    update((draft) => {
      draft.installation = installation;
      draft.installationError = "";
    });
  } catch (error) {
    if (!stillCurrent(generation, session)) return;
    mark("installation", false);
    update((draft) => {
      draft.installationError = error instanceof OperatorReadError ? error.code : "unavailable";
    });
  }
  if (!stillCurrent(generation, session)) return;
  update((draft) => {
    draft.installationLoading = false;
  });
}
