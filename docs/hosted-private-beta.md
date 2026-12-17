# Assisted private beta

This does not create a Cloudflare Worker, a D1 database, or a Marmot namespace, and it does not invite a customer, open registration, or bill anyone. An explicit execute writes those names into a local ledger. The production installation is refused.

The production Worker `watchdog` stays a trusted-operator install. A customer project is not added to it.

## What one customer would get

`plan_provision` names a separate stack:

- a Worker whose name is `watchdog-<customer>`, never `watchdog`
- a D1 database `watchdog-<customer>-db`
- a Marmot namespace `watchdog-<customer>-marmot`
- issued credential ids for a sender, an enable flag, a target, and a probe token

The ids are slots. The plan does not contain an `nsec` or any other key. `apply_provision` is the dry run and creates nothing. `execute_provision` creates the database first. A Cloudflare account does not create the Worker or the Marmot namespace in that step; those stay absent, the database id is kept, and a later deploy resumes the same stack. `watchdog-hosted apply` writes a local ledger when `--execute` is set and `--provider memory` is selected (the default). With `--provider cloudflare --account-id <32-hex> --execute`, D1 provisioning uses the Cloudflare API when `CLOUDFLARE_API_TOKEN` is set. `watchdog-hosted deploy` writes nothing unless `--execute` is set. That file sets `HOSTED_INSTANCE`, the dedicated D1 binding, and a new Marmot Durable Object. It does not copy production routes, transfers, or targets, and monitoring stays off. `deploy --execute` runs `wrangler deploy` from `--watchdog-root` (default: current directory). `refresh` re-reads the Worker and namespace and records the bindings only when the live settings match this customer. `activate` turns monitoring on only after that verification, and only with `--execute`. `destroy --provider cloudflare` deletes through that account. A memory ledger cannot delete a stack that records a Cloudflare account. A Worker name, database name, database id, or Marmot namespace id of the internal production installation is refused before a create or a delete.

The assisted beta is at most five of those stacks. A sixth id is refused. Each stack's credential ids are distinct. A catalog that names another customer's id does not validate.

## What the customer can configure

A hosted catalog is an allowlist. A field is accepted only when that exact id was issued for that slot. An unknown name is refused even when it does not look like a secret. A sender id cannot be used as a probe token. An operator layer, and a self-hosted binding such as `SHOP_BOT_NSEC` or `SHOP_ADDRESS`, is refused.

These kinds stay off because a hosted instance cannot restrict them yet: `tcp`, `dns`, `tls_expiry`, `nostr_relay`, and `blossom`. `http`, `http_json`, and `signed_heartbeat` remain.

Caps, checked when the catalog is validated or when a hosted probe runs:

| Cap                                 | Value                         |
| ----------------------------------- | ----------------------------- |
| Monitors                            | 20                            |
| Shortest interval                   | 60 seconds                    |
| Request body                        | empty                         |
| Response                            | 256 KiB                       |
| Concurrent probes                   | 2                             |
| Notification recipients             | 3 when `HOSTED_INSTANCE=true` |
| Retention recorded for the instance | 14 days                       |

`HOSTED_INSTANCE=true` also refuses a private-network probe and does not follow redirects. The production Worker does not set that variable. The Worker and the native process load it through their configuration lists, and a catalog cannot turn it off. Private addresses, metadata hosts, and a DNS answer that mixes a public address with a private one stay blocked for every public probe. On Cloudflare a hosted probe also rejects a hostname target.

## Trust

A hosted instance shares the Cloudflare account. The operator can see monitoring targets, alert text, history, managed sender keys, and integration credentials. Encrypted delivery does not hide those from the operator. Self-hosting is the sovereignty option. The hosted service is not trustless.

## Recovery and offboarding

`prepare_backup` keeps the catalog document, a check-history count, and the schema ids. It drops a Marmot conversation and a cryptographic snapshot even when the caller still has both. The document does not include an `nsec`, a probe token, or MLS state. `backup_document` is version 1. `restore_backup` reads that document and writes nothing. `restore_isolated` writes the accepted catalog to the caller's own target after that check. A document that still carries a conversation or a snapshot is refused, and the refusal does not echo the payload. Version 2 (`watchdog-hosted backup` and `restore`) copies the retained operational rows into another SQLite file, checks a SHA-256 tag, and leaves monitoring unpublished. The procedure is [hosted-recovery.md](hosted-recovery.md).

`check_upgrade` returns pending migration ids when the applied list is a prefix of the binary's list. It does not apply SQL. A gap, a duplicate, an empty id, or an id the binary does not list is `schema_unsupported`. Asking the check to restore a snapshot is refused. `watchdog-hosted upgrade --execute --database` applies the named prefix to that SQLite file and records each id only after its statement commits.

Restoring a Marmot conversation is refused. Recovery is a new onboarding. A stale cryptographic snapshot is not copied onto a live object. The hosted process still refuses the credential backup and recovery routes.

Offboarding sanitizes the catalog, names the Worker, database, and namespace to delete, and records 14 days of retention. `execute_offboard` deletes those three recorded resources only when the caller confirms it and a version 2 export for that customer verifies with monitoring paused. Without that confirmation, or without that export, it deletes nothing.

Diagnostics for one customer name that customer's worker and a redacted note. They do not include another customer's stack.

## Cost you can count here

This is not a Cloudflare invoice, and a free tier is not the cost of five customers.

Five monitors at a 60-second interval are 7,200 checks a day. Five customers at that shape are 36,000 checks a day. That is a lower bound for the shared account, because the account is still shared and the count does not include Durable Object requests, Marmot sync, logs, or support time. If every check also sent one notification, the notification upper bound is the same number of deliveries. A trusted install prunes check history after 7 days. A process with `HOSTED_INSTANCE=true` prunes it after 14 days. Rollups kept for 400 days on a trusted install are not the customer cap. The quota fixture is still an estimate: a dimension the caller did not measure stays unmeasured, and the result is not an invoice.

`estimate_quota` multiplies samples the caller records. A dimension left out of the fixture stays unmeasured, including Worker CPU, D1 reads and writes, index bytes, Durable Object requests, Marmot sync, sealed snapshot bytes, log events, and account limits. The check count and the retention row count still come from the formula above. The result's source is `fixture`. It is not an invoice and it is not a reading from the production account.

Support time is written down during a real beta. This document does not invent it.

## Still required before an external person uses an instance

This dry run does not satisfy the rest of the entry criteria: a deploy of the qualified SHA through the production workflow, a recorded provider acceptance plus physical WhiteNoise delivery, a dead-man drill that pages from scheduler silence, or a measured Cloudflare bill for one instance. No customer is invited from here.
