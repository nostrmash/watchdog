import { api as request } from "../api/client";
import type { JsonObject } from "../api/contracts";
import { currentState } from "./operator";

export async function api(
  path: string,
  options?: { method?: string; body?: unknown },
): Promise<{ status: number; ok: boolean; data: JsonObject }> {
  const result = await request(path, currentState().token, {
    method: options?.method || "GET",
    body: options?.body !== undefined ? JSON.stringify(options.body) : undefined,
  });
  return { status: result.status, ok: result.ok, data: result.data };
}
