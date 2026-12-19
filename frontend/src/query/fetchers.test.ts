import { describe, expect, it } from "vitest";
import { OperatorReadError } from "./fetchers";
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
