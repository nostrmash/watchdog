/* Runtime checks for operator API bodies. A response that is not a valid
   object is not evidence. Missing collections stay missing. */

import {
  parseBody,
  catalogDocumentSchema,
  effectiveRouteSchema,
  onboardingSchema,
  overviewSchema,
  type CatalogDocument,
  type EffectiveRoute,
  type OnboardingBody,
  type OverviewBody,
} from "./schemas";

export type JsonObject = Record<string, unknown>;
export type { CatalogDocument, EffectiveRoute, OnboardingBody };

export function readObject(value: unknown): JsonObject | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  return value as JsonObject;
}

export function readList(value: unknown): unknown[] | null {
  return Array.isArray(value) ? value : null;
}

export function readOverview(value: unknown): OverviewBody | null {
  const parsed = parseBody(overviewSchema, value);
  return parsed.ok ? parsed.data : null;
}

export function readOnboarding(value: unknown): OnboardingBody | null {
  const parsed = parseBody(onboardingSchema, value);
  return parsed.ok ? parsed.data : null;
}

export function readEffective(value: unknown): EffectiveRoute | null {
  const parsed = parseBody(effectiveRouteSchema, value);
  return parsed.ok ? parsed.data : null;
}

export function readCatalogDocument(value: unknown): CatalogDocument | null {
  if (typeof value !== "string" || !value) return null;
  try {
    const parsed = parseBody(catalogDocumentSchema, JSON.parse(value));
    return parsed.ok ? parsed.data : null;
  } catch {
    return null;
  }
}
