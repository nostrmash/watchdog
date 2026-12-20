import * as L from "../model/model";
import { storedTheme } from "../ui/core";
import type { ManageState, OperatorState } from "./types";

export function freshEvidence(): OperatorState["evidence"] {
  return {
    overview: L.emptyEvidence(),
    daily: L.emptyEvidence(),
    incidents: L.emptyEvidence(),
    closed: L.emptyEvidence(),
    failed: L.emptyEvidence(),
    dismissed: L.emptyEvidence(),
    deliveries: L.emptyEvidence(),
    catalog: L.emptyEvidence(),
    transports: L.emptyEvidence(),
    diagnostics: L.emptyEvidence(),
    installation: L.emptyEvidence(),
  };
}

export function freshManage(): ManageState {
  return {
    revision: null,
    baseRevision: null,
    observedRevision: null,
    layer: null,
    observedLayer: null,
    catalogChanged: false,
    conflict: null,
    revisions: [],
    credentials: [],
    credentialsKnown: false,
    note: "",
    noteKind: "",
    archiveText: "",
    draft: {},
    fieldErrors: {},
    error: "",
    rosterPhase: "",
    editingRoute: "",
    dirty: false,
    catalogKnown: false,
  };
}

export function freshOperatorState(): OperatorState {
  return {
    token: "",
    signInError: "",
    bootError: "",
    signingIn: false,
    tokenVisible: false,
    publicStatus: false,
    settingsSection: "services",
    operator: true,
    expanded: {},
    detail: {},
    silence: {},
    maintenance: {},
    message: null,
    busy: false,
    acting: false,
    refreshes: 0,
    test: { projectId: "", transport: "nip17", result: null, sending: false },
    manage: freshManage(),
    tab: "overview",
    monitorFilter: "",
    monitorFilterKind: "all",
    monitorProject: "",
    incidentFilter: "all",
    confirm: null,
    confirmReturn: "",
    focusHeading: false,
    undoIds: [],
    dismissPick: {},
    maintenanceNote: {},
    installationError: "",
    installationLoading: false,
    readinessLoading: false,
    systemLoading: false,
    deliveryFilter: "all",
    theme: storedTheme(),
    collapsed: false,
    timelineRange: "",
    timelineAll: false,
    closedShown: 20,
    attentionAll: false,
    settingsFormOpen: false,
    evidence: freshEvidence(),
    expandedDelivery: {},
    expandedSecurity: {},
    renaming: "",
  };
}

export function cloneOperatorState(state: OperatorState): OperatorState {
  return {
    ...state,
    expanded: { ...state.expanded },
    detail: { ...state.detail },
    silence: { ...state.silence },
    maintenance: { ...state.maintenance },
    test: { ...state.test },
    manage: {
      ...state.manage,
      revisions: state.manage.revisions.slice(),
      credentials: state.manage.credentials.slice(),
      draft: { ...state.manage.draft },
      fieldErrors: { ...state.manage.fieldErrors },
      conflict: state.manage.conflict
        ? { ...state.manage.conflict, body: { ...state.manage.conflict.body } }
        : null,
    },
    undoIds: state.undoIds.slice(),
    dismissPick: { ...state.dismissPick },
    maintenanceNote: { ...state.maintenanceNote },
    evidence: { ...state.evidence },
    expandedDelivery: { ...state.expandedDelivery },
    expandedSecurity: { ...state.expandedSecurity },
    message: state.message ? (state.message.slice() as OperatorState["message"]) : null,
    confirm: state.confirm,
  };
}
