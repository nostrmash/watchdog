import { describe, expect, it } from "vitest";
import { monitorFormSchema, routeFormSchema } from "./schemas";

describe("monitor form schema", () => {
  it("accepts a complete monitor", () => {
    expect(
      monitorFormSchema.safeParse({
        monitorName: "Orders web",
        monitorId: "orders-web",
        monitorProject: "orders",
        monitorKind: "http",
        monitorUrl: "https://orders.example/health",
        monitorAddress: "",
        monitorPredicate: "",
        monitorEquals: "",
        monitorBody: "",
        monitorStatus: "200",
        monitorLatency: "0",
        monitorRecord: "A",
        monitorExpected: "",
        monitorWarn: "14",
        monitorSha: "",
        monitorSecret: "",
        monitorProfile: "",
        monitorHub: "",
        monitorRegion: "",
        monitorInterval: "60",
        monitorFailure: "2",
        monitorRecovery: "2",
        monitorSeverity: "critical",
        monitorPublic: false,
      }).success,
    ).toBe(true);
  });

  it("rejects a missing project and an invalid id", () => {
    const parsed = monitorFormSchema.safeParse({
      monitorName: "Orders web",
      monitorId: "Orders",
      monitorProject: "",
      monitorKind: "http",
      monitorUrl: "",
      monitorAddress: "",
      monitorPredicate: "",
      monitorEquals: "",
      monitorBody: "",
      monitorStatus: "200",
      monitorLatency: "0",
      monitorRecord: "A",
      monitorExpected: "",
      monitorWarn: "14",
      monitorSha: "",
      monitorSecret: "",
      monitorProfile: "",
      monitorHub: "",
      monitorRegion: "",
      monitorInterval: "60",
      monitorFailure: "2",
      monitorRecovery: "2",
      monitorSeverity: "critical",
      monitorPublic: false,
    });
    expect(parsed.success).toBe(false);
  });
});

describe("route form schema", () => {
  it("rejects a webhook that is not HTTPS", () => {
    expect(
      routeFormSchema.safeParse({
        recipient: "",
        group: false,
        groupName: "",
        webhookUrl: "http://example.invalid/hook",
        telegramCredential: "",
        telegramChat: "",
        emailCredential: "",
        emailRecipients: "",
      }).success,
    ).toBe(false);
  });
});
