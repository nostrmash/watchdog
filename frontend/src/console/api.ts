import { api as request } from "../api/client";
import type { JsonObject } from "../api/contracts";
import { currentState } from "./operator";

export async function api(
  path: string,
  options?: { method?: string; body?: unknown; token?: string; signal?: AbortSignal },
): Promise<{ status: number; ok: boolean; data: JsonObject }> {
  const token = options?.token !== undefined ? options.token : currentState().token;
  const result = await request(path, token, {
    method: options?.method || "GET",
    body: options?.body !== undefined ? JSON.stringify(options.body) : undefined,
    signal: options?.signal,
  });
  return { status: result.status, ok: result.ok, data: result.data };
}
