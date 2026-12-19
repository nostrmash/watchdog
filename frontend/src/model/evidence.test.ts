import { describe, expect, it } from "vitest";
import { applyEvidence, emptyEvidence, evidenceState } from "./model";

describe("evidence", () => {
  it("keeps last successful evidence after a failed refresh", () => {
    const first = applyEvidence(emptyEvidence(), { ok: true }, 1000);
    const second = applyEvidence(first, { ok: false, error: "unavailable" }, 2000);
    expect(evidenceState(second)).toBe("stale");
    expect(second.observedAt).toBe(1000);
  });

  it("does not treat a missing first read as healthy", () => {
    const missing = applyEvidence(emptyEvidence(), { ok: false }, 1000);
    expect(evidenceState(missing)).toBe("unavailable");
  });
});
