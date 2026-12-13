# Assisted private beta

This is a dry run for a future dedicated instance. It does not create a Worker, a D1 database, or a Marmot namespace. It does not invite a customer, open registration, or bill anyone.

The production Worker `watchdog` stays a trusted-operator install. A customer project is not added to it.

## What one customer would get

`plan_provision` names a separate stack:

- a Worker whose name is `watchdog-<customer>`, never `watchdog`
- a D1 database `watchdog-<customer>-db`
- a Marmot namespace `watchdog-<customer>-marmot`
- issued credential ids for a sender, an enable flag, a target, and a probe token

The ids are slots. The plan does not contain an `nsec` or any other key. `apply_provision` refuses to create the resources.

The assisted beta is at most five of those stacks. A sixth id is refused. Each stack's credential ids are distinct. A catalog that names another customer's id does not validate.

## What the customer can configure

A hosted catalog is an allowlist. A field is accepted only when that exact id was issued for that slot. An unknown name is refused even when it does not look like a secret. A sender id cannot be used as a probe token. An operator layer, and a self-hosted binding such as `SHOP_BOT_NSEC` or `SHOP_ADDRESS`, is refused.

These kinds stay off because a hosted instance cannot restrict them yet: `tcp`, `dns`, `tls_expiry`, `nostr_relay`, and `blossom`. `http`, `http_json`, and `signed_heartbeat` remain.

Caps, checked when the catalog is validated or when a hosted probe runs:

| Cap | Value |
| --- | --- |
| Monitors | 20 |
| Shortest interval | 60 seconds |
| Request body | empty |
| Response | 256 KiB |
| Concurrent probes | 2 |
| Notification recipients | 3 when `HOSTED_INSTANCE=true` |
| Retention recorded for the instance | 14 days |

`HOSTED_INSTANCE=true` also refuses a private-network probe and does not follow redirects. The production Worker does not set that variable. The Worker and the native process load it through their configuration lists, and a catalog cannot turn it off. Private addresses, metadata hosts, and a DNS answer that mixes a public address with a private one stay blocked for every public probe. On Cloudflare a hosted probe also rejects a hostname target.

## Trust

A hosted instance shares the Cloudflare account. The operator can see monitoring targets, alert text, history, managed sender keys, and integration credentials. Encrypted delivery does not hide those from the operator. Self-hosting is the sovereignty option. The hosted service is not trustless.

## Recovery and offboarding

A backup lists the catalog document and check-history counts. It does not include an `nsec`, a probe token, a Marmot conversation, MLS state, or a cryptographic snapshot.

An upgrade applies only migrations the binary lists, and only when the applied list is a prefix of that list. An unknown applied id is `schema_unsupported`.

Restoring a Marmot conversation is refused. Recovery is a new onboarding. A stale cryptographic snapshot is not copied onto a live object.

Offboarding sanitizes the catalog, names the Worker, database, and namespace to delete, and records 14 days of retention. `execute_offboard` does not delete anything.

Diagnostics for one customer name that customer's worker and a redacted note. They do not include another customer's stack.

## Cost you can count here

This is not a Cloudflare invoice, and a free tier is not the cost of five customers.

Five monitors at a 60-second interval are 7,200 checks a day. Five customers at that shape are 36,000 checks a day. That is a lower bound for the shared account, because the account is still shared and the count does not include Durable Object requests, Marmot sync, logs, or support time. If every check also sent one notification, the notification upper bound is the same number of deliveries. The current check-history prune on a trusted install is 7 days. The customer plan records 14 days and does not change that trusted prune. Rollups kept for 400 days on a trusted install are not the customer cap.

Support time is written down during a real beta. This document does not invent it.

## Still required before an external person uses an instance

This dry run does not satisfy the rest of the entry criteria: a deploy of the qualified SHA through the production workflow, a recorded provider acceptance plus physical WhiteNoise delivery, a dead-man drill that pages from scheduler silence, or a measured Cloudflare bill for one instance. No customer is invited from here.
