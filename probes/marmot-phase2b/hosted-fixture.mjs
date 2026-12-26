/* global Response, URL -- Provided by the isolated Cloudflare Worker runtime. */
import { MarmotSender as ApplicationSender } from "./worker/index.js";

export class MarmotSender {
  constructor(state, env) {
    this.state = state;
    this.application = new ApplicationSender(state, env);
  }

  fetch(request) {
    if (new URL(request.url).pathname === "/qualification-restart") {
      this.state.abort("qualification requested a cold restart");
    }
    return this.application.fetch(request);
  }
}

const operations = new Set([
  "onboard",
  "create_group",
  "send",
  "self_update",
  "ingest",
  "publication",
  "inspect_operation",
  "readiness",
  "status",
  "stage_push",
  "maintain",
  "key_package",
  "join_welcome",
  "phase2a_migration",
  "phase2a_history",
  "phase2a_attempt_batch",
  "phase2a_bounded_attempt",
  "phase2a_attempt_index_integrity",
  "phase2a_push_index_integrity",
  "phase2a_receipt",
  "phase2a_storage_envelope",
  "phase2a_settle_due",
  "qualification_restart",
]);

export default {
  async fetch(request, env) {
    if (request.method !== "POST" ||
        request.headers.get("authorization") !== `Bearer ${env.MARMOT_OPERATOR_TOKEN}`) {
      return new Response("denied", { status: 403 });
    }
    const raw = await request.text();
    if (raw.length > 128 * 1024) return new Response("body limit", { status: 413 });
    const body = JSON.parse(raw);
    if (!operations.has(body.op) || body.publish ||
        (body.relays ?? []).some((relay) => relay !== "ws://127.0.0.1:8556")) {
      return new Response("outside the synthetic workload", { status: 403 });
    }
    const sender = env.QUALIFICATION.idFromName("phase2b-attempts");
    const path = body.op === "qualification_restart" ? "qualification-restart" : "marmot";
    try {
      return await env.QUALIFICATION.get(sender).fetch(
        `http://localhost/${path}?sender=phase2b-attempts`,
        {
          method: "POST",
          headers: {
            authorization: request.headers.get("authorization"),
            "content-type": "application/json",
          },
          body: raw,
        },
      );
    } catch (error) {
      // Only the authenticated isolated qualification client sees synthetic errors.
      return new Response(String(error), { status: 400 });
    }
  },
};
