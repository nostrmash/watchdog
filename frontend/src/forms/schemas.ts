import { z } from "zod";
import "../api/schemas";

const monitorId = z
  .string()
  .trim()
  .regex(
    /^[a-z][a-z0-9-]{0,63}$/,
    "A monitor id starts with a letter and then uses lowercase letters, digits and hyphens.",
  );

export const monitorFormSchema = z.object({
  monitorName: z.string().trim().min(1, "Enter a monitor name."),
  monitorId,
  monitorProject: z.string().trim().min(1, "Choose a project."),
  monitorKind: z.string().trim().min(1),
  monitorUrl: z.string(),
  monitorAddress: z.string(),
  monitorPredicate: z.string(),
  monitorEquals: z.string(),
  monitorBody: z.string(),
  monitorStatus: z.string(),
  monitorLatency: z.string(),
  monitorRecord: z.string(),
  monitorExpected: z.string(),
  monitorWarn: z.string(),
  monitorSha: z.string(),
  monitorSecret: z.string(),
  monitorProfile: z.string(),
  monitorHub: z.string(),
  monitorRegion: z.string(),
  monitorInterval: z
    .string()
    .trim()
    .refine((value) => {
      const parsed = Number(value);
      return Number.isFinite(parsed) && parsed >= 60 && parsed <= 86400;
    }, "The interval is 60 to 86400 seconds."),
  monitorFailure: z
    .string()
    .trim()
    .refine((value) => {
      const parsed = Number(value);
      return Number.isInteger(parsed) && parsed >= 1 && parsed <= 10;
    }, "Enter a whole number from 1 to 10."),
  monitorRecovery: z
    .string()
    .trim()
    .refine((value) => {
      const parsed = Number(value);
      return Number.isInteger(parsed) && parsed >= 1 && parsed <= 10;
    }, "Enter a whole number from 1 to 10."),
  monitorSeverity: z.enum(["critical", "warning"]),
  monitorPublic: z.boolean(),
});

export const routeFormSchema = z.object({
  recipient: z.string(),
  group: z.boolean(),
  groupName: z.string(),
  webhookUrl: z
    .string()
    .trim()
    .refine((value) => !value || value.startsWith("https://"), "The address has to use HTTPS."),
  telegramCredential: z.string(),
  telegramChat: z.string(),
  emailCredential: z.string(),
  emailRecipients: z.string(),
});

export type MonitorFormValues = z.infer<typeof monitorFormSchema>;
export type RouteFormValues = z.infer<typeof routeFormSchema>;

export function monitorDefaults(draft: Record<string, string>): MonitorFormValues {
  return {
    monitorName: draft.monitorName || "",
    monitorId: draft.monitorId || "",
    monitorProject: draft.monitorProject || "",
    monitorKind: draft.monitorKind || "http",
    monitorUrl: draft.monitorUrl || "",
    monitorAddress: draft.monitorAddress || "",
    monitorPredicate: draft.monitorPredicate || "",
    monitorEquals: draft.monitorEquals || "",
    monitorBody: draft.monitorBody || "",
    monitorStatus: draft.monitorStatus || "200",
    monitorLatency: draft.monitorLatency || "0",
    monitorRecord: draft.monitorRecord || "A",
    monitorExpected: draft.monitorExpected || "",
    monitorWarn: draft.monitorWarn || "14",
    monitorSha: draft.monitorSha || "",
    monitorSecret: draft.monitorSecret || "",
    monitorProfile: draft.monitorProfile || "",
    monitorHub: draft.monitorHub || "",
    monitorRegion: draft.monitorRegion || "",
    monitorInterval: draft.monitorInterval || "60",
    monitorFailure: draft.monitorFailure || "2",
    monitorRecovery: draft.monitorRecovery || "2",
    monitorSeverity: draft.monitorSeverity === "warning" ? "warning" : "critical",
    monitorPublic: draft.monitorPublic === "yes",
  };
}

export function routeDefaults(draft: Record<string, string>): RouteFormValues {
  return {
    recipient: draft.recipient || "",
    group: draft.group === "yes",
    groupName: draft.groupName || "",
    webhookUrl: draft.webhookUrl || "",
    telegramCredential: draft.telegramCredential || "",
    telegramChat: draft.telegramChat || "",
    emailCredential: draft.emailCredential || "",
    emailRecipients: draft.emailRecipients || "",
  };
}
