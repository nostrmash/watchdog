import { afterEach, describe, expect, it } from "vitest";
import { beginSession, endSession } from "./operator";
import { cloneOperatorState, freshOperatorState } from "./operator-state";
import { resetOperatorQueries } from "../query/client";
import { queryClient } from "../query/client";
import { operatorKeys } from "../query/keys";
import { currentSession } from "./operator";
import { readiness } from "../query/server";

afterEach(() => {
  resetOperatorQueries();
  endSession();
});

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

  it("keeps last-known onboarding evidence in the query cache", () => {
    beginSession();
    const body = {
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
    };
    queryClient.setQueryData(operatorKeys.onboarding(currentSession(), "nostrmash"), body);
    const slot = readiness("nostrmash");
    expect(slot.data?.join).toBe("tokens_missing");
    expect(slot.data?.conversation).toBe("group");
  });
});
