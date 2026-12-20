import { describe, expect, it } from "vitest";
import { state, update } from "./operator";
import { cloneOperatorState, freshOperatorState } from "./operator-state";

describe("operator state", () => {
  it("clones nested collections so a later write cannot rewrite the previous snapshot", () => {
    const first = freshOperatorState();
    first.manage.draft.monitorName = "Orders";
    first.expanded["orders-web"] = true;
    const second = cloneOperatorState(first);
    second.manage.draft.monitorName = "Billing";
    second.expanded["orders-web"] = false;
    expect(first.manage.draft.monitorName).toBe("Orders");
    expect(first.expanded["orders-web"]).toBe(true);
  });

  it("stores plain last-known readiness when a failed refresh writes proxy values back", () => {
    update((draft) => {
      draft.readiness.nostrmash = {
        evidence: {
          tried: true,
          ok: true,
          stale: false,
          failed: false,
          observedAt: 1,
          error: "",
        },
        data: {
          join: "tokens_missing",
          conversation: "group",
          effective: {
            recipient: { configured: true, source: "environment" },
            sender: { configured: true, source: "environment" },
            channels: {
              marmot: { enabled: true, required: true, source: "project" },
              nip17: { enabled: true, required: false, source: "default" },
              telegram: { enabled: false, required: false, source: "default" },
              webhook: { enabled: false, required: false, source: "default" },
              email: { enabled: false, required: false, source: "default" },
            },
            alertsEnabled: true,
            nip17Enabled: true,
            marmotEnabled: true,
          },
        },
      };
    });
    const slot = state.readiness.nostrmash;
    expect(slot).toBeTruthy();
    if (!slot) return;
    update((draft) => {
      draft.readiness.nostrmash = {
        evidence: slot.evidence,
        data: slot.data,
      };
    });
    expect(state.readiness.nostrmash?.data?.join).toBe("tokens_missing");
    expect(state.readiness.nostrmash?.data?.conversation).toBe("group");
  });
});
