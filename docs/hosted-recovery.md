# Hosted recovery

This is the recovery boundary for one dedicated instance. It does not create a Cloudflare Worker, a D1 database, or a Marmot namespace. It does not set `HOSTED_INSTANCE` on the production Worker, invite a customer, send an alert, or bill anyone.

The functions live in `crates/watchdog-core/src/hosted.rs`. They return data to the caller. They do not open a database and they do not call Cloudflare.

## What a backup keeps

`prepare_backup` takes a customer catalog, a check-history count, and the schema ids already applied. It also accepts a Marmot conversation and a cryptographic snapshot so a caller can hand over everything it still holds. Those two values are not fields of the result. `backup_document` is the JSON that may be stored:

- `version`, which is 1
- `catalog`, the customer document, with issued credential ids only
- `checkHistoryCount`
- `schema`, migration ids such as `0001_init`
- `excluded`, the fixed list: `nsec`, probe tokens, a Marmot conversation, MLS state, and a cryptographic snapshot

The history count has to fit the hosted cap: 20 monitors, a 60-second interval, and 14 days, which is 403,200 rows. A larger count is refused.

Version 2 is the operational backup. `seal_operational_backup` writes the retained rows, not a count: monitor state, incidents, check history, rollups, maintenance windows, catalog revisions and audits, vendor checks, observed versions, scheduler run metadata, and sanitized notification rows. Each text cell is bounded. Columns that carry a token, secret, nonce, or ciphertext are omitted. Notification payloads and envelopes are stored as empty strings. Queued and retrying notification rows are rewritten to `historical` and their claims are cleared, so a restore cannot send them again. The document's `version` is 2. `monitoringPaused` is true. `integrity` is the SHA-256 of the canonical JSON without that field. A changed byte, a different customer, a schema that is not a prefix of this binary's migrations, or the production database or namespace id is refused.

`SqliteStore::export_operational_backup` reads those tables from a native database. `restore_operational_backup` runs against a database this binary has already migrated, then replaces those tables in one transaction. A duplicate key or a bad row rolls the transaction back and leaves the previous rows in place. The catalog head's revision is cleared, scheduler leases are deleted, and sealed credential rows are not copied. Publishing the catalog again is what resumes monitoring. `watchdog-hosted backup --execute` and `watchdog-hosted restore --execute` are that path. The restore still requires the customer's applied stack record, and it refuses a database file named for the production installation. Version 1 restore is unchanged.

The catalog has to validate for that customer. Another customer's ids, a self-hosted binding, an operator layer, and key material are refused. If the catalog text contains the conversation body or the snapshot body, the backup is refused instead of stored. The error text does not include that body.

A hosted process still refuses the operator routes that back up or recover credential material (`backup` and `recover`). This document is not those routes. It does not contain an `nsec`, a probe token, or sealed ciphertext.

## What a restore accepts

`restore_backup` reads that JSON and returns the catalog and the history count. `wrote_database` is false. `restored_conversation` and `restored_cryptographic_snapshot` are false. The document's `version` has to be 1. `restore_isolated` performs the same checks and then writes the catalog and the pending migration ids to the target the caller supplies. That target is not the production database. A stack record that carries the production database id or the production Marmot namespace id is refused before the target is touched.

The document may contain only `version`, `catalog`, `checkHistoryCount`, `schema`, and `excluded`. `version` must be 1. A conversation, MLS state, a cryptographic snapshot, an `nsec`, a probe token, credentials, or ciphertext is refused, including when the key is nested inside the catalog. The refusal does not echo the payload. `restore_conversation` and `restore_cryptographic_snapshot` stay refusals. Recovery of a conversation is a new onboarding.

The backup schema has to be a non-empty prefix of the binary's migration list. Pending ids are reported and are not applied. A gap, a duplicate, or an unknown id is `schema_unsupported`, and the catalog is not returned.

## Upgrade

`check_upgrade` is the same prefix rule, with a few extra refusals: an empty migration id, a duplicate id in either list, and an id that is not shaped like `0001_init`. An empty applied list is a new database and returns every id the binary lists. The check does not apply SQL. `applies` is false. `restores_cryptographic_state` is false. Passing `restore_snapshot: true` is refused before any id is compared. A stale snapshot is not copied onto a live object, including during an upgrade.

`plan_upgrade` remains the prefix comparison. `check_upgrade` is the one a hosted restore uses.

`watchdog-hosted d1-export` prints the Wrangler command that exports the remote customer D1 named in `--wrangler-config` to the `--output` SQL file. `--execute` runs that command. The same hosted-customer config checks and production refusals apply as for `d1-migrations-apply`. The SQL dump is a disaster-recovery artifact. A version 2 operational backup still comes from `watchdog-hosted backup --execute` against a SQLite file that reflects that database. `watchdog-hosted remote-restore` verifies a version 2 backup for the customer, builds bounded `d1 execute --remote --file` batches that clear catalog publication and reload the retained rows, and runs them with `--execute`. Credentials, leases, and Marmot state are still excluded. Monitoring stays paused until the catalog is published again.

Cloudflare offboarding does not accept `--database` as proof of the live stack. `watchdog-hosted destroy --execute --confirm-destroy --provider cloudflare` exports remote D1 SQL, imports it in an isolated SQLite file, seals a fresh version 2 document, and requires `--backup` to match that export within 24 hours. Worker settings have to show monitoring and alerts off; the ledger refreshes before deletion. `scripts/hosted-remote-operational-backup.sh` still runs `d1-export`, imports with `sqlite3`, and writes the version 2 JSON when called with `--execute`.

`watchdog-hosted d1-migrations-apply` prints the Wrangler command that applies the migration files in this binary to the customer D1 named in `--wrangler-config`. `--execute` runs that command. The config has to be a hosted customer file: `HOSTED_INSTANCE`, this database, and the dedicated Marmot class. A config path or body that names the production database, or a file that is missing that isolation, is refused before Wrangler starts. Wrangler records a migration in that D1 only when the statement succeeds. This command does not mark the ledger ahead of that, and it does not roll a remote migration back. `watchdog-hosted upgrade --execute --database <file> --schema <ids>` applies those statements. `--schema` has to be a leading prefix of this binary's migrations, in order. The ids already committed in that file are the applied list. Each pending statement runs in its own transaction with the insert into `schema_migrations`. A failed statement leaves that id and every later id unrecorded, and the stack record keeps the ids that committed. `applies` is true only after SQL ran. The command refuses a file named for the production installation. Without `--execute` it prints the pending count and writes nothing. Without `--database` it does not record ids.

## Catalog and credentials

The catalog document can move to another database of the same customer because it names issued ids, not key material. Importing it is the normal catalog publish path, after `restore_backup` has accepted the document. This dry run does not publish it.

That portability is the catalog only. It is not a Marmot conversation, and it does not reattach a sender's MLS state.

Credential ids in the catalog are references. The backup does not carry the sender secret, a probe token, or a platform token. A customer who receives the backup receives the catalog and the history count. They do not receive key material from this path.

Sender recovery is a new issued sender and a new conversation. Do not paste a previous `nsec` into the replacement. The backup does not have one, and the hosted credential routes do not recover one.

## Durable Object loss and re-onboarding

Losing the Marmot namespace loses the conversation. The replacement is a new onboarding with the recipient. Exporting or restoring the catalog does not rebuild it. Do not copy the Durable Object's storage, an MLS snapshot, or a cryptographic backup onto the new object or onto the live object.

## Compromise

Treat the issued sender and any platform token for that instance as exposed. Do not copy a snapshot taken before the compromise onto the live object or onto a replacement. Plan the replacement with `plan_provision`. That names a new Worker, database, and namespace and does not create them. Re-onboard the conversation as a new conversation. `plan_offboard` names the old Worker, database, and namespace and records 14 days of retention. `execute_offboard` deletes them only when the caller confirms the recorded customer stack and supplies a version 2 export for that customer. The export has to verify, name that customer, and keep monitoring paused. A missing export, another customer's export, or a document that fails its integrity check leaves the stack in place. The caller keeps that file for the retention window. The command does not delete the production installation. `watchdog-hosted destroy --execute --confirm-destroy` requires `--backup`. With the default memory provider it also requires `--database`. The file has to match the database just read: same customer, same schema, same retained rows, and a `createdAt` within 24 hours. A valid export of an older or different database leaves the stack in place. With `--provider cloudflare` and `--wrangler-config`, the live comparison comes from a fresh remote export instead of `--database`. `--provider cloudflare` deletes the recorded resources on that account after the Worker settings show monitoring and alerts off. A memory ledger does not report that deletion. A resource that is already gone is skipped so a partial delete can be retried. The namespace is removed with the Worker.

## Retention

The customer plan records 14 days, and a hosted process prunes check history on that window. A backup does not extend it. Offboarding records the same 14 days. The trusted install's 7-day check prune and 400-day rollups are unchanged.

## Quotas

`estimate_quota` takes a fixture: monitor count, interval, fanout, and any samples the caller recorded for one instance. Samples scale by five, the customer cap. These dimensions stay unmeasured when the fixture omits them:

- Worker invocations
- CPU milliseconds
- D1 reads and D1 writes
- index bytes
- Durable Object requests
- Marmot sync
- sealed snapshot bytes
- log events
- account limits

The check count, the notification upper bound, and the retention row count are the cap formula from `local_cost`, not a Cloudflare reading. Five monitors at 60 seconds are 7,200 checks a day and 100,800 retention rows. Five instances at that shape are 36,000 checks and 504,000 rows. The estimate's source is `fixture` and `invoice` is false. Support time is still unmeasured.

## Still not done

No Worker, database, or namespace is created. Production `HOSTED_INSTANCE` stays unset. No customer is invited. No alert is sent. A measured Cloudflare bill, WhiteNoise acceptance, and a dead-man drill are still required before an external person uses an instance.
