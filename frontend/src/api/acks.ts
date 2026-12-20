import { z } from "zod";
import { parseBody } from "./schemas";

const id = z.string().min(1);
const revision = z.number().finite().int().nonnegative();

const acknowledgedSchema = z.object({ id, acknowledged: z.literal(true) }).passthrough();
const restoredSchema = z.object({ id, dismissed: z.literal(false) }).passthrough();
const dismissedOlderSchema = z
  .object({ dismissed: z.number().finite().int().nonnegative() })
  .passthrough();
const retrySchema = z
  .object({
    id,
    status: z.literal("queued"),
    mode: z.enum(["same_operation", "new_submission", "reconcile"]),
  })
  .passthrough();
const incidentActionSchema = z
  .object({
    id,
    monitorId: z.string().min(1),
    status: z.enum(["acked", "silenced"]),
  })
  .passthrough();
const maintenanceStartSchema = z
  .object({
    id,
    monitorId: z.string().min(1).optional(),
    status: z.string().min(1).optional(),
  })
  .passthrough();
const maintenanceEndSchema = z.object({ id, status: z.literal("ended") }).passthrough();
const catalogWriteSchema = z
  .object({
    revision: revision.nullable(),
    unchanged: z.boolean().optional(),
  })
  .passthrough();
const testAlertSchema = z
  .object({
    alertId: id,
    deliveryState: z.string().min(1),
  })
  .passthrough();
const tryCheckSchema = z.object({ status: z.string().min(1) }).passthrough();
const rosterSchema = z
  .object({
    phase: z.string().min(1).optional(),
    error: z.string().optional(),
  })
  .passthrough();

function matches(path: string, pattern: RegExp) {
  return pattern.test(path.split("?")[0] || path);
}

function pathId(path: string, index: number) {
  const part = (path.split("?")[0] || path).split("/")[index] || "";
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

function sameId(data: unknown, expected: string) {
  return Boolean(
    data &&
    typeof data === "object" &&
    "id" in data &&
    typeof (data as { id?: unknown }).id === "string" &&
    (data as { id: string }).id === expected,
  );
}

export function acknowledgeMutation(
  path: string,
  status: number,
  data: unknown,
): { ok: true } | { ok: false } {
  if (matches(path, /\/v1\/outbox\/[^/]+\/ack$/)) {
    return parseBody(acknowledgedSchema, data).ok && sameId(data, pathId(path, 3))
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/outbox\/[^/]+\/restore$/)) {
    return parseBody(restoredSchema, data).ok && sameId(data, pathId(path, 3))
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/outbox\/failed\/dismiss$/)) {
    return parseBody(dismissedOlderSchema, data).ok ? { ok: true } : { ok: false };
  }
  if (matches(path, /\/v1\/outbox\/[^/]+\/retry$/)) {
    return parseBody(retrySchema, data).ok && sameId(data, pathId(path, 3))
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/incidents\/[^/]+\/(ack|silence)$/)) {
    return parseBody(incidentActionSchema, data).ok && sameId(data, pathId(path, 3))
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/monitors\/[^/]+\/maintenance$/)) {
    return status === 201 && parseBody(maintenanceStartSchema, data).ok
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/maintenance\/[^/]+\/end$/)) {
    return parseBody(maintenanceEndSchema, data).ok && sameId(data, pathId(path, 3))
      ? { ok: true }
      : { ok: false };
  }
  if (matches(path, /\/v1\/operator\/monitors\/try$/)) {
    return parseBody(tryCheckSchema, data).ok ? { ok: true } : { ok: false };
  }
  if (path.indexOf("/v1/operator/") === 0) {
    return parseBody(catalogWriteSchema, data).ok ? { ok: true } : { ok: false };
  }
  if (matches(path, /\/v1\/diagnostics\/test-alert$/)) {
    return status === 202 && parseBody(testAlertSchema, data).ok ? { ok: true } : { ok: false };
  }
  if (matches(path, /\/v1\/diagnostics\/marmot\/onboard$/)) {
    return parseBody(rosterSchema, data).ok ? { ok: true } : { ok: false };
  }
  return { ok: false };
}
