import type {
  Evidence,
  IncidentEvidence,
  MonitorEvidence,
  ProjectRef,
  SecurityEvidence,
} from "../model/types";
import type { JsonObject, OnboardingBody } from "../api/contracts";

export type ThemePreference = "light" | "dark" | "system";

export type Project = ProjectRef & {
  id: string;
  name?: string;
  alerts?: Record<string, AlertRoute>;
};

export type AlertRoute = {
  recipient?: string;
  conversation?: string;
  groupName?: string;
  webhookUrl?: string;
  telegramCredential?: string;
  telegramChat?: string;
  emailCredential?: string;
  emailRecipients?: string[];
};

export type Scheduler = {
  state?: string;
  successAt?: number;
  catalogRevision?: number;
  headRevision?: number;
  error?: string;
};

export type MaintenanceWindow = {
  id?: string;
  monitorId?: string;
  until?: number;
  reason?: string;
  active?: boolean;
  startsAt?: number;
  endsAt?: number;
  note?: string;
};

export type Monitor = MonitorEvidence & {
  id: string;
  name?: string;
  projectId?: string;
  kind?: string;
  severity?: string;
  intervalSeconds?: number;
  public?: boolean;
  lastCheckAt?: number | null;
  lastSuccessAt?: number | null;
  latencyMs?: number | null;
  consecutiveFailures?: number;
  errorClass?: string | null;
  uptime?: Record<string, number | null>;
  dailyUptime?: Array<number | null>;
  security?: SecurityEvidence | null;
  project?: string;
  url?: string;
  address?: string;
  predicate?: string;
  predicateEquals?: string;
  bodyContains?: string;
  expectedStatus?: number;
  maxLatencyMs?: number;
  recordType?: string;
  expected?: string;
  warnDays?: number;
  sha256?: string;
  routingProfile?: string;
  hubName?: string;
  hubRegion?: string;
  failureThreshold?: number;
  recoveryThreshold?: number;
  heartbeat?: {
    receivedAt?: number;
    progressChangedAt?: number;
  } | null;
  maintenance?: MaintenanceWindow | null;
};

export type Overview = {
  generatedAt: number;
  operator?: boolean;
  monitoringEnabled?: boolean;
  alertsEnabled?: boolean;
  recording?: boolean;
  scheduler?: Scheduler;
  projects: Project[];
  monitors: Monitor[];
  maintenanceWindows?: MaintenanceWindow[];
  firstDay?: number;
};

export type Incident = IncidentEvidence & {
  id: string;
  monitorId?: string;
  projectId?: string;
  severity?: string;
  openedAt?: number;
  closedAt?: number;
  ackedAt?: number;
  silencedUntil?: number;
  closedBecause?: string;
  errorClass?: string;
  kind?: string;
  openReason?: string;
  reminderCount?: number;
  durationMs?: number;
  closeReason?: string;
};

export type Delivery = {
  id: string;
  state?: string;
  monitorId?: string;
  incidentId?: string;
  destination?: string;
  messageState?: string;
  pushState?: string;
  updatedAt?: number;
  dismissedAt?: number;
  error?: string;
  reason?: string;
  lastError?: string;
  attemptCount?: number;
};

export type FailedAlert = Delivery & {
  dismissed?: boolean;
};

export type DailyHold = {
  uptime?: Record<string, number | null>;
  days?: Array<number | null>;
};

export type MonitorDetail = {
  loading?: boolean;
  stale?: boolean;
  error?: string;
  windows?: Record<
    string,
    { checks?: number; uptime?: number; down?: number; averageLatencyMs?: number | null }
  >;
  checks?: Array<{
    at?: number;
    latencyMs?: number | null;
    status?: string;
    errorClass?: string | null;
  }>;
  days?: Array<{ dayStart?: number; day?: number; checks?: number; uptime?: number }>;
  nextBefore?: number | null;
  loadedAt?: number;
};

export type ReadinessSlot = {
  evidence: Evidence;
  data: OnboardingBody | null;
};

export type CatalogLayer = {
  projects?: Project[];
  monitors?: Monitor[];
  routes?: Record<string, AlertRoute>;
  paused?: string[];
  removedMonitors?: Array<{ id?: string; name?: string }>;
};

export type CatalogConflict = {
  path: string;
  body: Record<string, unknown>;
  done: string;
  expectedRevision: number | null;
  observedRevision: number | null;
  reviewedRevision: number | null;
  session: string;
  stale: boolean;
};

export type ManageState = {
  revision: number | null;
  baseRevision: number | null;
  observedRevision: number | null;
  layer: CatalogLayer | null;
  observedLayer: CatalogLayer | null;
  catalogChanged: boolean;
  conflict: CatalogConflict | null;
  revisions: JsonObject[];
  credentials: Array<{
    id?: string;
    usable?: boolean;
    kind?: string;
    fingerprint?: string;
    projectId?: string;
    purpose?: string;
    publicKey?: string;
  }>;
  credentialsKnown: boolean;
  note: string;
  noteKind: string;
  archiveText: string;
  draft: Record<string, string>;
  fieldErrors: Record<string, string>;
  error: string;
  rosterPhase: string;
  rosterTarget?: string;
  editingRoute: string;
  dirty: boolean;
  catalogKnown: boolean;
  tried?: [string, string] | null;
  trying?: boolean;
};

export type ConfirmState = {
  title: string;
  body: string;
  label: string;
  action: () => void;
};

export type EvidenceMap = {
  overview: Evidence;
  incidents: Evidence;
  closed: Evidence;
  failed: Evidence;
  dismissed: Evidence;
  deliveries: Evidence;
  catalog: Evidence;
  transports: Evidence;
  diagnostics: Evidence;
  installation: Evidence;
};

export type OperatorState = {
  token: string;
  signInError: string;
  bootError: string;
  signingIn: boolean;
  tokenVisible: boolean;
  publicStatus: boolean;
  settingsSection: string;
  operator: boolean;
  overview: Overview | null;
  daily: Record<string, DailyHold>;
  firstDay: number;
  openIncidents: Incident[];
  openTruncated?: boolean;
  closedIncidents: Incident[];
  closedTruncated: boolean;
  failed: FailedAlert[];
  dismissed: FailedAlert[];
  failedCounts: { active: number; dismissed: number };
  deliveries: Delivery[];
  expanded: Record<string, boolean>;
  detail: Record<string, MonitorDetail>;
  silence: Record<string, number>;
  maintenance: Record<string, number>;
  message: [string, ...unknown[]] | null;
  busy: boolean;
  acting: boolean;
  refreshes: number;
  test: {
    projectId: string;
    transport: string;
    result: [string, string] | null;
    sending: boolean;
  };
  manage: ManageState;
  tab: string;
  monitorFilter: string;
  monitorFilterKind: string;
  monitorProject: string;
  incidentFilter: string;
  confirm: ConfirmState | null;
  confirmReturn: string;
  focusHeading: boolean;
  focusReturn?: string;
  undoIds: string[];
  dismissPick: Record<string, boolean>;
  readiness: Record<string, ReadinessSlot>;
  readinessLoading?: boolean;
  maintenanceNote: Record<string, string>;
  system: { transports: JsonObject | null; diagnostics: JsonObject | null };
  systemLoading?: boolean;
  installation: JsonObject | null;
  installationError: string;
  installationLoading?: boolean;
  deliveryFilter: string;
  theme: string;
  collapsed: boolean;
  timelineRange: string;
  timelineAll: boolean;
  closedShown: number;
  attentionAll: boolean;
  settingsFormOpen: boolean;
  evidence: EvidenceMap;
  expandedDelivery: Record<string, boolean>;
  expandedSecurity: Record<string, boolean>;
  renaming: string;
  resizing?: boolean;
};

export type Column = [string, string];
export type ChipOption = [string, string, number?];
export type CountCell = {
  state?: string;
  known: boolean;
  value: string;
  kind: string;
  note: string;
};
