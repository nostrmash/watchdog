import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Miniflare, convertV4MiniflareOptions } from "miniflare";
const input = JSON.parse(readFileSync(0, "utf8"));
const open = () =>
  new Miniflare(
    convertV4MiniflareOptions({
      modules: true,
      script: "export default { fetch() { return new Response(); } }",
      d1Databases: { OUTBOX: "marmot-audit-outbox" },
      resourcePersistencePath: process.argv[2],
      telemetry: { enabled: false },
    }),
  );
let mf = open();
let db = await mf.getD1Database("OUTBOX");
try {
  await db.batch([input.create, ...input.changes].map((statement) => db.prepare(statement)));
  await db
    .prepare(
      `INSERT INTO alert_outbox
    (id, alert_class, monitor_id, project_id, dedupe_key, destination, severity, state, payload_text,
     next_attempt_at, created_at, updated_at, operation_started_at, message_state, message_event_id, transport_disposition, auth_ambiguous_reconciles)
    VALUES ('ambiguous', 'incident', 'probe', 'phase2b-settlement', 'ambiguous', 'marmot', 'warning',
     'retrying', 'fixture alert', ?1, ?1, ?1, ?1, 'completion_unknown', ?2, 'reconcile', 1)`,
    )
    .bind(input.started, input.event)
    .run();
  assert.equal(
    (
      await db
        .prepare(input.select)
        .bind(input.started + 900000)
        .all()
    ).results.length,
    0,
  );
  assert.deepEqual(
    (
      await db
        .prepare(input.select)
        .bind(input.started + 900001)
        .all()
    ).results,
    [{ id: "ambiguous" }],
  );
  assert.equal(
    (
      await db
        .prepare(input.settle)
        .bind(input.started + 900001, "ambiguous", "fixture-completion")
        .run()
    ).meta.changes,
    1,
  );
} finally {
  await mf.dispose();
}
mf = open();
try {
  db = await mf.getD1Database("OUTBOX");
  const row = await db
    .prepare(
      "SELECT state,message_state,message_event_id,settled_at FROM alert_outbox WHERE id='ambiguous'",
    )
    .first();
  assert.deepEqual(row, {
    state: "failed",
    message_state: "completion_unknown",
    message_event_id: input.event,
    settled_at: input.started + 900001,
  });
  assert.equal(
    (
      await db
        .prepare(input.select)
        .bind(input.started + 900002)
        .all()
    ).results.length,
    0,
  );
} finally {
  await mf.dispose();
}
