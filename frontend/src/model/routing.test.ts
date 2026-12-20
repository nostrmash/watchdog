import { describe, expect, it } from "vitest";
import { channelReadiness } from "./model";

const joined = {
  sender: true,
  recipient: true,
  conversation: "direct",
  join: "joined",
  recipientTokenReady: true,
  effective: {
    recipient: { configured: true, source: "catalog", fingerprint: "npub1f…ture" },
    sender: { configured: true, source: "catalog" },
    channels: {
      marmot: { enabled: true, required: true, source: "environment" },
      nip17: { enabled: false, required: false, source: "environment" },
      telegram: { enabled: false, required: false, source: "default" },
      webhook: { enabled: true, required: false, source: "default" },
      email: { enabled: false, required: false, source: "default" },
    },
    alertsEnabled: true,
    nip17Enabled: true,
    marmotEnabled: true,
  },
};

describe("effective alert routing", () => {
  it("uses the backend channel flag instead of a global enablement guess", () => {
    const nip17 = channelReadiness({
      transport: "nip17",
      route: { recipient: "npub1fixturerecipientonly", conversation: "direct" },
      routeState: "current",
      onboarding: joined,
      onboardingState: "current",
      alertsEnabled: true,
    });
    expect(nip17.state).toBe("disabled");
    expect(nip17.reason).toMatch(/not routed for this project/);
  });

  it("does not treat a configured optional channel as proven delivery", () => {
    const webhook = channelReadiness({
      transport: "webhook",
      route: { webhookUrl: "https://hooks.example/watchdog" },
      routeState: "current",
      onboarding: joined,
      alertsEnabled: true,
    });
    expect(webhook.label).toBe("Configured");
    expect(webhook.reason).toMatch(/test alert verifies delivery/);
  });
});
