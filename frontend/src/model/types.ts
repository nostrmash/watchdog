export type EvidenceState = "loading" | "current" | "stale" | "unavailable";

export type Evidence = {
  tried: boolean;
  ok: boolean;
  stale: boolean;
  failed: boolean;
  observedAt: number;
  error: string;
};

export type EvidenceResult = {
  ok?: boolean;
  error?: string;
};

export type SecurityEvidence = {
  errorCode?: string;
  advisoriesStale?: boolean;
  releasesStale?: boolean;
  coverage?: string;
  succeededAt?: number | null;
  advisoriesState?: string;
  releasesState?: string;
  advisoriesCheckedAt?: number | null;
  releasesCheckedAt?: number | null;
};

export type MonitorEvidence = {
  id?: string;
  name?: string;
  projectId?: string;
  status?: string;
  enabled?: boolean;
  stale?: boolean;
  maintenance?: unknown;
  security?: SecurityEvidence | null;
};

export type DayEvidence = {
  dayStart?: number;
  day?: number;
  checks?: number;
  uptime?: number;
};

export type WindowTotals = {
  checks?: number;
  uptime?: number;
  down?: number;
  averageLatencyMs?: number | null;
};

export type IncidentEvidence = {
  id?: string;
  monitorId?: string;
  severity?: string;
  ackedAt?: number;
  silencedUntil?: number;
  openedAt?: number;
  closedAt?: number;
};

export type CheckEvidence = {
  at?: number;
  latencyMs?: number | null;
  status?: string;
};

export type DeliveryRow = {
  id?: string;
  state?: string;
  monitorId?: string;
  incidentId?: string;
  destination?: string;
  messageState?: string;
  pushState?: string;
  updatedAt?: number;
  dismissedAt?: number | null;
  lastError?: string | null;
};

export type ProjectRef = {
  id?: string;
  name?: string;
};

export type AttentionFields = {
  key: string;
  bucket: string;
  kind?: string;
  title?: string;
  monitorId?: string;
  projectId?: string;
  topic?: string;
  source?: string;
  project?: string;
  detail?: string;
  age?: string;
  action?: () => void;
  sort?: string;
};

export type AttentionItem = {
  key: string;
  rank: number;
  bucket: string;
  kind?: string;
  title?: string;
  monitorId: string;
  projectId: string;
  topic: string;
  source: string;
  project: string;
  detail: string;
  age: string;
  action?: () => void;
  sort: string;
};

export type RouteEvidence = {
  recipient?: string;
  conversation?: string;
  groupName?: string;
  webhookUrl?: string;
  telegramCredential?: string;
  telegramChat?: string;
  emailCredential?: string;
  emailRecipients?: string[];
};

export type EffectiveRecipient = {
  configured?: boolean;
  source?: string;
  fingerprint?: string;
};

export type EffectiveChannel = {
  enabled?: boolean;
  required?: boolean;
  source?: string;
};

export type OnboardingEvidence = {
  recipient?: unknown;
  sender?: unknown;
  recipientKey?: string;
  conversation?: string;
  conversationAuthority?: string;
  join?: string;
  recipientTokenReady?: boolean;
  effective?: {
    recipient?: EffectiveRecipient;
    sender?: { configured?: boolean; source?: string };
    channels?: {
      marmot?: EffectiveChannel;
      nip17?: EffectiveChannel;
      telegram?: EffectiveChannel;
      webhook?: EffectiveChannel;
      email?: EffectiveChannel;
    };
    alertsEnabled?: boolean;
    nip17Enabled?: boolean;
    marmotEnabled?: boolean;
  };
};

export type ReadinessInput = {
  transport?: string;
  route?: RouteEvidence;
  onboarding?: OnboardingEvidence | null;
  onboardingState?: string;
  onboardingAt?: number;
  now?: number;
  routeState?: string;
  alertsEnabled?: boolean;
  credentialsKnown?: boolean;
  credentials?: Array<{ id?: string; usable?: boolean }>;
};

export type TransportPayload = {
  contract?: string;
  projects?: Array<{
    projectId?: string;
    latestDeliveries?: DeliveryRow[];
    transports?: Record<
      string,
      {
        health?: string;
        reason?: string;
        lastAcceptedMessageAt?: number | null;
        lastAcceptedPushAt?: number | null;
        lastConfirmedAt?: number | null;
      }
    >;
    sampleStatus?: string;
    observedAt?: number;
  }>;
};
