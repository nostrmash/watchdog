/* Runtime checks for operator API bodies. A response that is not an object
   is not evidence. Fields the page does not understand are left for the
   presentation model, which already treats missing evidence as unknown.

   Zod was evaluated for these checks. The full library added about 84 kB to
   the compiled console and pushed the existing 410 kB ceiling. These checks
   keep the same rule without that transfer cost. */

export type JsonObject = Record<string, unknown>;

export function readObject(value: unknown): JsonObject | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  return value as JsonObject;
}

export type EffectiveRoute = {
  nip17Enabled?: boolean;
  marmotEnabled?: boolean;
  recipient?: {
    configured?: boolean;
    source?: string;
    fingerprint?: string;
  };
  sender?: {
    configured?: boolean;
  };
};

function optionalBoolean(value: unknown): boolean {
  return value === undefined || typeof value === "boolean";
}

function optionalString(value: unknown): boolean {
  return value === undefined || typeof value === "string";
}

export function readList(value: unknown): unknown[] {
  return Array.isArray(value) ? value : [];
}

export type OnboardingBody = JsonObject & {
  conversation?: string;
  conversationAuthority?: string;
  join?: string;
  recipientKey?: string;
  recipientTokenReady?: boolean;
  recipient?: unknown;
  sender?: unknown;
  effective?: EffectiveRoute;
};

export function readOnboarding(value: unknown): OnboardingBody | null {
  const body = readObject(value);
  if (!body) return null;
  if (body.effective !== undefined && readEffective(body.effective) === null) return null;
  return {
    ...body,
    conversation: typeof body.conversation === "string" ? body.conversation : undefined,
    conversationAuthority:
      typeof body.conversationAuthority === "string" ? body.conversationAuthority : undefined,
    join: typeof body.join === "string" ? body.join : undefined,
    recipientKey: typeof body.recipientKey === "string" ? body.recipientKey : undefined,
    recipientTokenReady:
      typeof body.recipientTokenReady === "boolean" ? body.recipientTokenReady : undefined,
    effective:
      body.effective === undefined ? undefined : readEffective(body.effective) || undefined,
  };
}

export function readEffective(value: unknown): EffectiveRoute | null {
  const body = readObject(value);
  if (!body) return null;
  if (!optionalBoolean(body.nip17Enabled) || !optionalBoolean(body.marmotEnabled)) return null;
  if (body.recipient !== undefined) {
    const recipient = readObject(body.recipient);
    if (!recipient) return null;
    if (
      !optionalBoolean(recipient.configured) ||
      !optionalString(recipient.source) ||
      !optionalString(recipient.fingerprint)
    ) {
      return null;
    }
  }
  if (body.sender !== undefined) {
    const sender = readObject(body.sender);
    if (!sender || !optionalBoolean(sender.configured)) return null;
  }
  return body as EffectiveRoute;
}
