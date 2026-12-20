import { api as request } from "../api/client";
import type { JsonObject } from "../api/contracts";
import { acknowledgeMutation } from "../api/acks";

export async function api(
  path: string,
  options: { method?: string; body?: unknown; token: string; signal?: AbortSignal },
): Promise<{ status: number; ok: boolean; data: JsonObject; invalid: boolean }> {
  const result = await request(path, options.token, {
    method: options.method || "GET",
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
    signal: options.signal,
  });
  if ((options.method || "GET") === "POST" && result.ok) {
    const ack = acknowledgeMutation(path, result.status, result.data);
    if (!ack.ok) {
      return { status: result.status, ok: false, data: result.data, invalid: true };
    }
  }
  return { status: result.status, ok: result.ok, data: result.data, invalid: result.invalid };
}
