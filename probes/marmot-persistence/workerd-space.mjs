/* Local-only Cloudflare SQLite probe. Uses the repository's locked Miniflare. */
import assert from "node:assert/strict";
import console from "node:console";
import { mkdtemp, rm } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import process from "node:process";
import { pathToFileURL } from "node:url";

const script = `
import { DurableObject } from "cloudflare:workers";

export class Space extends DurableObject {
    async fetch() {
        const sql = this.ctx.storage.sql;
        sql.exec("CREATE TABLE sample (id INTEGER PRIMARY KEY, payload BLOB NOT NULL)");
        const block = new Uint8Array(8192);
        this.ctx.storage.transactionSync(() => {
            for (let id = 0; id < 768; id++) sql.exec("INSERT INTO sample VALUES (?,?)", id, block);
        });
        const before = sql.databaseSize;
        const rowsDeleted = sql.exec("DELETE FROM sample WHERE id < 736").rowsWritten;
        const after = sql.databaseSize;
        const results = {};
        for (const command of [
            "PRAGMA page_size",
            "PRAGMA freelist_count",
            "PRAGMA auto_vacuum",
            "PRAGMA incremental_vacuum",
            "PRAGMA optimize",
            "VACUUM"
        ]) {
            try {
                results[command] = { supported: true, rows: sql.exec(command).toArray() };
            } catch (error) {
                results[command] = { supported: false, error: String(error) };
            }
        }
        this.ctx.storage.transactionSync(() => {
            for (let id = 0; id < 368; id++) sql.exec("INSERT INTO sample VALUES (?,?)", id, block);
        });
        return Response.json({ before, after, refill: sql.databaseSize, rowsDeleted, results });
    }
}
export default { fetch(request, env) { return env.SPACE.getByName("synthetic-pages").fetch(request); } };
`;

async function main() {
  const workerDirectory = process.argv[2];
  if (!workerDirectory)
    throw new Error("Pass the local Marmot Worker directory with npm dependencies");
  const resolveLocal = createRequire(join(resolve(workerDirectory), "package.json")).resolve;
  const { Miniflare } = await import(pathToFileURL(resolveLocal("miniflare")).href);
  const root = await mkdtemp(join(tmpdir(), "marmot-workerd-space-"));
  let emulator;
  try {
    emulator = new Miniflare({
      host: "127.0.0.1",
      enableDevRegistry: false,
      resourcePersistencePath: root,
      workers: [
        {
          config: {
            name: "synthetic-space",
            compatibilityDate: "2026-11-26",
            manifest: {
              mainModule: "probe.mjs",
              modules: { "probe.mjs": { type: "esm", contents: script } },
            },
            exports: { Space: { type: "durable-object", storage: "sqlite" } },
            env: {
              SPACE: { type: "durable-object", worker: "synthetic-space", exportName: "Space" },
            },
          },
        },
      ],
    });
    const response = await emulator.dispatchFetch("http://127.0.0.1");
    assert.equal(response.status, 200);
    const result = await response.json();
    assert.equal(result.rowsDeleted, 736);
    assert(result.after < result.before);
    assert(result.refill > result.after);
    console.log(JSON.stringify(result, null, 2));
  } finally {
    if (emulator) await emulator.dispose();
    await rm(root, { force: true, recursive: true });
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
