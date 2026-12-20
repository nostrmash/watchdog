import { describe, expect, it } from "vitest";
import {
  applyEvidence,
  deliveryPosture,
  emptyEvidence,
  evidenceState,
  incidentSummary,
} from "./model";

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

  it("does not call an unavailable incident list an all-clear", () => {
    const missing = applyEvidence(emptyEvidence(), { ok: false }, 1000);
    const summary = incidentSummary(missing, [], 1000);
    expect(summary.kind).toBe("warn");
    expect(summary.text).toMatch(/not proof that nothing is open/);
    expect(summary.text).not.toMatch(/No incident is open/);
  });

  it("does not call unavailable delivery evidence clear", () => {
    const missing = applyEvidence(emptyEvidence(), { ok: false }, 1000);
    const posture = deliveryPosture(
      { attempts: missing, failures: missing, rows: [], failed: [], failedCounts: { active: 0 } },
      1000,
    );
    expect(posture.kind).toBe("warn");
    expect(posture.label).toBe("Unavailable");
    expect(posture.current).toBe(false);
  });
});
