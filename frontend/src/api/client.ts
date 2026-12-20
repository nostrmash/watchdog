import { readObject, type JsonObject } from "./contracts";

export type Json = JsonObject;

export type ApiResult = {
  ok: boolean;
  status: number;
  data: Json;
  invalid: boolean;
};

const TOKEN_KEY = "watchdog.token";

export function readToken(): string {
  try {
    return sessionStorage.getItem(TOKEN_KEY) || "";
  } catch {
    return "";
  }
}

export function writeToken(token: string): void {
  sessionStorage.setItem(TOKEN_KEY, token);
}

export function clearToken(): void {
  sessionStorage.removeItem(TOKEN_KEY);
}

export async function api(path: string, token: string, init?: RequestInit): Promise<ApiResult> {
  const headers = new Headers(init?.headers);
  if (token) headers.set("authorization", "Bearer " + token);
  if (init?.body && !headers.has("content-type")) headers.set("content-type", "application/json");
  const response = await fetch(path, {
    ...init,
    headers,
    cache: "no-store",
    credentials: "omit",
  });
  let parsed: unknown = null;
  try {
    parsed = await response.json();
  } catch {
    /* A refusal from a runtime may be plain text. */
  }
  const data = readObject(parsed);
  return {
    ok: response.ok && data !== null,
    status: response.status,
    data: data || {},
    invalid: response.ok && data === null,
  };
}
