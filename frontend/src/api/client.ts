export type Json = Record<string, unknown>;

export type ApiResult = {
  ok: boolean;
  status: number;
  data: Json;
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
  const response = await fetch(path, { ...init, headers });
  let data: Json = {};
  try {
    const parsed: unknown = await response.json();
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      data = parsed as Json;
    }
  } catch {
    data = {};
  }
  return { ok: response.ok, status: response.status, data };
}
