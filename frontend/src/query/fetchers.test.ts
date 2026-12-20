import { afterEach, describe, expect, it, vi } from "vitest";
import { fetchCatalog, OperatorReadError } from "./fetchers";
import { overviewSchema, parseBody } from "../api/schemas";

describe("query fetch validation", () => {
  it("does not accept a successful HTTP body with a missing collection", () => {
    const parsed = parseBody(overviewSchema, {
      generatedAt: 1,
      operator: true,
      monitoringEnabled: true,
      alertsEnabled: true,
      recording: true,
      projects: [],
    });
    expect(parsed.ok).toBe(false);
    const error = new OperatorReadError(200, "invalid_response");
    expect(error.code).toBe("invalid_response");
  });
});

describe("catalog fetch validation", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("rejects a malformed serialized catalog document before it can be cached", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        return new Response(JSON.stringify({ revision: 3, document: "{not-json" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }),
    );
    await expect(fetchCatalog("operator-token")).rejects.toMatchObject({
      code: "invalid_response",
    });
  });

  it("accepts an authoritatively absent catalog", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => {
        return new Response(JSON.stringify({ revision: null, document: null }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }),
    );
    await expect(fetchCatalog("operator-token")).resolves.toEqual({
      revision: null,
      document: null,
    });
  });
});
