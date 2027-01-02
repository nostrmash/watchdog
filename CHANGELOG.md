# Changelog

## Unreleased

## 0.6.6 - 2027-01-02

- Add revision-fenced Marmot capacity increases for granular accounts. Expanded storage keeps a separate elective-publication limit and preserves the existing settlement reserves and maintenance policies.

## 0.6.5 - 2027-01-02

- Prepare a compatible Marmot rollback reader with an independent elective-publication limit for expanded accounts.
- Distinguish the elective limit from total unresolved journal obligations in capacity diagnostics.
- Accumulate daily capacity observations for MWIL accounts using their actual admission envelope.

## 0.6.4 - 2027-01-01

- Add account-scoped Marmot maintenance for settled alert preparations and inactive migration sources. Both policies are disabled by default.
- Report retention policy status and authenticated migration-source size in existing diagnostics.

## 0.6.3 - 2027-01-01

- Persist bounded native deferred recovery when an MWG5 Marmot alert reaches the foreground budget. The existing scheduler retries the same alert after recovery.

## 0.6.2 - 2027-01-01

- Record the native cause of a refused epoch-pinned Marmot chat in existing Worker logs.

## 0.6.1 - 2026-12-31

- Report the compiled Marmot reader revision in authenticated diagnostics so operators can verify the deployed reader during rollout and rollback.

## 0.6.0 - 2026-12-31

- Add the compatible granular Marmot persistence reader for Cloudflare. Existing accounts keep their authoritative storage format until an operator explicitly promotes them.
- Preserve existing conversations, exact publication retries and durable recovery across the controlled migration.

## 0.5.6 - 2026-12-27

- Keep Marmot chat preparation moving when a pending optional notification payload cannot be decoded. Preserve the authenticated input and replay evidence.
- Give due Marmot deliveries precedence over earlier deliveries that were rescheduled later, within the existing severity order.
- Report a fixed admission check and reason in authorized diagnostics, with no change to retry handling.

## 0.5.5 - 2026-12-27

- Fix Marmot relay synchronization so a recoverable ingress or relay failure preserves the unresolved query window. Historical catch-up keeps its high-water mark across restarts. A saturated one-second window remains visible in diagnostics, and other synchronization streams continue independently.
- Update the native Linux and BSD Marmot Secret Service dependency to `zbus` 6.9.0 for RUSTSEC-2026-0724.

## 0.5.4 - 2026-12-26

- Add a compatible reader for Marmot’s authenticated publication and retirement format. Existing conversations stay on their current storage until an authorized account migration.
- Keep delivery, retry and late acknowledgement work bounded as publication histories grow. Protect pending roster tests and preserve ordered evidence when a publication retires.
- Add read-only migration eligibility and report remaining elective capacity and settlement-reserve deficits. Production migration requires a separate account-scoped write grant.

## 0.5.3 - 2026-12-26

- Repair Marmot KeyPackage publication for legacy accounts with an authenticated canonical retirement. The existing account, conversations, historical tombstone and private bundles are preserved. Subsequent maintenance reuses the same signed recovery event while its private bundle is usable.
- Reserve the canonical and recovery KeyPackage operation identities so an unrelated publication cannot claim them. A transient history read failure can be retried without an integrity hold.

## 0.5.1 - 2026-12-23

- Prevent mobile Safari from zooming into the operator token field during sign-in.

## 0.5.0 - 2026-12-23

- The operator dashboard shows the installed version and latest stable release for BTCPay Server and Alby Hub. Available updates appear in Overview, and Monitors marks stale release data.
- GitHub conditional vendor reads now treat a 304 response with an empty body as fresh coverage. The Worker HTTP client previously failed those reads because workers-rs maps a null Fetch body to an unreadable stream. After a token miss, an anonymous rate limit is reported as `rate_limited` and the last valid cache is kept without holding the token feed.
- Catalog credentials now seal with a fresh platform nonce instead of a nonce derived from the credential id and secret. Existing sealed rows remain readable because opening still uses the stored nonce and the same `CATALOG_SEAL_KEY`. Synthetic fixtures generated from the revision immediately before the digest 0.11 upgrade confirm that old catalog, snapshot, hash, MAC, HKDF and push records still open.
- Operator contract tests now require complete vendor coverage to keep fresh advisory and release feeds, and they record that a healthy or down service check can coexist with unavailable coverage.
- Playwright qualifies the operator console in Chromium, Firefox and WebKit without replacing the existing Chrome fixture, layout or screenshot suites. The new scan measures text contrast, resolves axe-core's previously incomplete contrast combinations, and covers sign-in, every operator section, catalog conflicts, Base UI dialogs, tablet and compact mobile navigation, loading, empty, error, coverage-gap, and stale or unavailable evidence in both themes. Dark chip counts and the dark bad navigation badge now meet 4.5:1. Confirmation dialogs return focus on Safari, where a click does not focus the opening button. WebKit VoiceOver focus guards are named. Playwright WebKit is not native Safari.
- Operator overview, incident, delivery, failed-alert and diagnostics responses are checked against `docs/operator-api-contract.json`. The Rust handlers and the dashboard fixtures must keep those required keys, field types, nullability and state words. Runtime Zod validation now rejects unknown monitor, coverage, scheduler and incident states, and complete coverage that is also marked stale. An unrecognized delivery state remains evidence rather than success. OpenAPI generation was not added: Watchdog has no canonical OpenAPI document, and the responses are already assembled as JSON.
- Vendor coverage now distinguishes cached stale feeds, rejected credentials and rate limits from a missing feed. Deploy verification names the Marmot storage reading behind a capacity warning. Those conditions remain warnings. A healthy service check is not treated as complete security coverage.
- Direct `sha2`, `hmac`, `hkdf`, and `chacha20poly1305` dependencies move together to the `digest` 0.11 releases. HMAC construction now imports `KeyInit`, and ChaCha20-Poly1305 nonces are built without the deprecated `from_slice` helper. MDK and OpenMLS still resolve `sha2` 0.10 transitively.
- Known-answer tests now cover SHA-256, HMAC-SHA256, HKDF-SHA256 and ChaCha20-Poly1305, and a fixed-nonce sealed snapshot fixture remains readable after the digest 0.11 upgrade.
- Dependency maintenance patches Wrangler, `ws`, ESLint transitives, and compatible Cargo lockfile updates. Nested `ws` below 8.23.4 and ESLint's `cross-spawn` 7.0.6 / `minimatch` 11.0.9 are overridden to patched compatible releases. `lint-staged` stays on 17.7.0 and `@hookform/resolvers` stays on 7.0.22 until those newer releases clear pnpm's 24-hour minimum release age. GitHub Actions that previously used mutable tags are pinned to commit SHAs. Dependabot now covers the frontend, Marmot Worker JavaScript, Cargo workspaces, research probes, and Docker bases, with grouped weekly minor and patch updates. Docker bases are pinned to verified multi-architecture index digests. CI audits all six Cargo lockfiles and records remaining Rust findings in `security/advisory-dispositions.json`.
- The operator console gives every source it reads one state and shows that state everywhere the value appears. A failed incident read leaves the last count marked as last known, in the summary tile, the posture row, the navigation badge, the attention queue and the Incidents section, and none of them calls it an all-clear. A list that was never read shows no number.
- `GET /v1/incidents` answers with the `limit` it applied and `truncated` when older incidents exist past it. The console reads the latest 100 open and the latest 100 resolved incidents, says "at least" when a list was cut, and marks the part of the timeline it did not load.
- Delivery posture reads the stored attempts and the failed-alert totals separately and is Clear only when both are current and empty. A terminal failure is red and a queued or retrying alert is amber in the tile, the posture row, the badge, the table and the attention queue. Relay acceptance is never shown in the colour of success.
- Alert readiness is read per project and fills in as each project answers. A channel is Ready, Not ready, Not configured, Disabled, Loading, Unable to verify, or last known. A reason is shown only when the server gave one, an optional channel that is not set up is not a failure, and Send test stays available for a route that was ready when last read.
- The attention queue keys a row by project and monitor id. A down or degraded monitor merges into its open incident. A delivery failure, a stale check and a security gap stay separate rows, and two monitors with one name in different projects are never merged.
- The incident timeline draws one lane per affected monitor id, fits its width from 320 to 1920 px, and marks brief incidents as points. Monitor detail says how many days of a 30 or 90 day window are recorded.
- System reports unavailable transport and heartbeat evidence as unavailable, not as none configured, and counts what the Content Security Policy blocked in the session without recording an address or script text. The policy is unchanged.
- Settings opened directly by address loads the part that was asked for. A server with no saved catalog is read as empty, and a server without `CATALOG_SEAL_KEY` says so once and offers no edit.
- The console reflows at 320 px, names each section in the page title, keeps a badge's meaning in the accessible name, and passes an axe-core scan of every section in both themes. The scan is a test dependency and is not part of the page.
- A poll on the Overview makes 6 requests where it made 9. The Monitors section holds about 43% fewer DOM nodes for a large inventory. The dashboard document is 331 kB, up from 242 kB, and its ceiling is lowered from 360 kB to 340 kB. The status page ceiling is lowered from 90 kB to 72 kB and the setup page ceiling from 280 kB to 115 kB.
- `tests/dashboard-fixture-browser.mjs` reads the rendered page for each evidence state, `tests/dashboard-layout-browser.mjs` checks every section at eight widths, and the `Dashboard visual evidence` workflow uploads a screenshot matrix with the base commit beside it. No screenshot is committed.

- The operator dashboard keeps last successful evidence after a failed refresh and marks it stale, ranks critical incidents above coverage warnings, counts failed alerts from the reported total rather than a capped list, and shows service availability separately from vendor security coverage. Relay acceptance is not described as device delivery.
- The operator console uses the Precision Console layout: a denser shell, a command-center Overview, a contained 90-day uptime strip, a delivery table, and first-class light and dark themes. Overview monitor JSON now includes vendor attempt, success, and feed-state fields already stored on the vendor row.
- Empty incident history still shows the timeline and recorded recoveries. Stale overview metrics are marked rather than left as a green all-clear, and tablet layouts keep the 90-day column inside a localized table scroll.
- Failed or stale refreshes mark Checks, infrastructure, and security coverage as stale instead of leaving a green all-clear. The incident timeline uses readable labels and lists each span. Notification rows show project, a real outcome, and expandable details. Missing history is labeled as no history rather than a recorded-day count.
- The 90-day uptime strip stays segmented and visible in a narrow table cell. Notification outcomes use the same relay-acceptance wording as the rest of the delivery table.
- A configured GitHub token is retried once when a vendor read returns no document. If that retry still returns no document, the public release or advisory list is read once unless the anonymous quota is blocked. A token rate limit is not retried anonymously, and an anonymous rate limit is not stored on the feed.

- Report `0.5.0` from the product workspace.
- `scripts/operational-acceptance.sh` bundles the local automatable v0.5.0 gate scripts; set `OPERATIONAL_ACCEPTANCE_HOSTED=1` to include `tests/runtime/hosted-lifecycle.sh`.
- `scripts/vendor_sustained_check.py` scores three consecutive complete vendor cycles from hourly `vendor_checks` exports without calling GitHub.
- The operator dashboard adds a health banner, relative last-updated time, incident and delivery nav badges, monitor quick filters, skeleton loading, partial-failure refresh, delivery rows sorted by time, keyboard refresh, posture and installation cues, incident filters with a summary banner, and monitor deep links from closed incidents. Non-zero summary tiles link into the right section.
- `watchdog-hosted remote-restore` verifies a version 2 operational backup and runs bounded Wrangler `d1 execute --remote --file` batches that reload retained rows without replaying credentials or monitoring.
- Cloudflare destroy compares the offboarding export to a fresh remote D1 export through `--wrangler-config` instead of operator-supplied `--database`, and refresh syncs the ledger before provider deletion when monitoring is already off in Worker settings.
- Deploy verification treats transport-health `degraded` and `unverified` as observational, not a missing Marmot route, so capacity warnings do not fail an otherwise healthy authority read.
- The hourly vendor cycle budgets time per vendor on Workers and attempts later vendors with the remaining slice instead of reserving a full request timeout up front.
- Imported customer D1 SQL reconciles Wrangler `d1_migrations` into `schema_migrations` before the native store opens, so operational backup export does not reapply SQL.
- The operator dashboard keeps the last incident and delivery data when a refresh partial fails, and infrastructure or delivery posture no longer shows all-clear on unknown monitors or queued retries alone.
- `scripts/hosted-remote-operational-backup.sh` exports remote customer D1 SQL, imports it with `sqlite3`, and writes a version 2 operational backup through `watchdog-hosted backup`.
- `docs/vendor-sustained-recovery.md` describes read-only evidence for three consecutive complete vendor cycles on Alby Hub and BTCPay.
- `watchdog-hosted d1-export` builds the Wrangler command that exports the remote customer D1 to a SQL file. It refuses production and incomplete hosted configs before Wrangler starts.
- `docs/implementation-progress.md`, `docs/operational-acceptance-checklist.md`, and `docs/vendor-sustained-recovery.md` record the v0.5.0 gate state after hosted lifecycle, dashboard, and CI qualifications on `main`.
- `native-marmot` opens `/dashboard` in Chrome, signs in, and walks hash navigation across overview, monitors, security, and a monitor deep link plus search.
- The operator dashboard uses section navigation with hash deep links. Overview separates infrastructure posture, delivery failures, scheduler health, and vendor coverage, lists what needs attention first, and adds monitor search plus a dedicated vendor security view.
- The operator dashboard redraws in place so search and the admin roster keep what you typed, confirms remove, rollback, roster commit and ending maintenance, and draws status with height as well as colour. Overview lists each problem once. Setup and the public status page use the same page.
- Setup is four stages: the service and check type, where alerts go, a test the operator sends, and turning monitoring on. A check can be tried once before it is saved. Probe secrets are sealed and referenced by id.
- Failed alerts can be dismissed and restored. A dismissed failure leaves the badge and health status, stays under Dismissed, and is still removed 30 days after it failed. Dismiss offers Undo. Settings is Services, Alerts, Credentials, Installation and History. Installation lists non-secret settings and reports tokens only as set or not set. The page can turn checks and alerts off when the server allows it, and a new monitor can use any catalog check type.
- `/setup` ships its own page script. Check types are a list with a one-line description, and TLS expiry and Electrum are hidden on Cloudflare. Field errors appear as the operator types, and a known error links to the step that fixes it. A failed alert shows one Failed label, and an unready alert channel says what is missing.
- CI runs `tests/runtime/hosted-lifecycle.sh` to qualify the hosted operator CLI on an isolated memory account: provision, upgrade, backup, restore, offboarding checks, cross-customer export refusal, and Cloudflare-account deletion refusal.
- Hosted provisioning creates the customer D1 first and keeps that id when the Worker still has to be deployed. The customer Wrangler file sets hosted isolation, the dedicated database, and a new Marmot Durable Object, and it leaves monitoring off. A dry run does not write that file. Bindings are recorded only after the live Worker settings match the stack. `activate` is the step that turns monitoring on. Destroying a Cloudflare stack goes through that account, requires a backup that matches the live database and is less than a day old, and does not treat a memory ledger as the deletion. A missing hosted setting, a production resource, or an active Worker blocks the step.
- `watchdog-hosted d1-migrations-apply` builds the Wrangler command for the customer D1 named in that config. It refuses a path or file that names the production database, or a config that is not a hosted customer file, before Wrangler starts.
- Hosted offboarding deletes a customer stack only after a version 2 export for that customer verifies and monitoring stays paused. Another customer's export, a broken integrity tag, or a missing `--backup` leaves the stack in place. The caller keeps the export for the 14-day retention window.
- `watchdog-hosted upgrade --execute --database` applies the named migration prefix to that customer SQLite file. Each id is recorded only after its statement commits. A failed statement leaves later ids unrecorded, and a file named for the production installation is refused.
- Image builds take the BuildKit builder from the public Google mirror and the Rust and Debian bases from public ECR. A Docker Hub token refusal no longer stops those jobs.
- A GitHub token request that fails before a document is returned is retried once without that token. The public list is stored as fresh coverage. A 5xx or transport failure is reported as `unavailable` instead of a stale-cache miss.
- A hosted operational backup is version 2. It stores the retained rows, a schema prefix, and a SHA-256 tag. Notification payloads, tokens, sealed credentials, leases, and Marmot state stay out. Restoring into an isolated SQLite database applies the binary's migrations, writes those rows in one transaction, and leaves the catalog unpublished so monitoring does not resume on its own.
- The workerd runtime fixture rejects a self-hosted catalog and a probe grant aimed at the wrong target when `HOSTED_INSTANCE` is set.
- An hourly vendor cycle fetches the stale feed of a pair first, orders vendors by the oldest cached source, and falls back to the public GitHub credential when the token quota is exhausted on a successful response. A hard rate-limit rejection still blocks the rest of that credential until reset, including across cron invocations. A sibling feed is not left stale behind an exhausted token.
- The Worker setup-page qualification walks `/setup` in Chrome against workerd, enables monitoring after the test alert is accepted, and an independent recipient decrypts that alert. The Worker browser check without Marmot still sends nothing.
- The native setup-page qualification enables monitoring after relay and push accept the test alert, then records at least one check for the configured monitor. Set `ACTIVATE_MONITORING=false` on the script to stop after the decrypted test alert.
- A transport-health notice tries the next eligible healthy route when the first cannot bind its destination or seal its message. A route that was queued is not also sent on another channel. A route that is disabled or unauthorized is not used. The episode stays unnotified when every route fails.
- A scoped GitHub token that answers 404 for a public vendor feed is retried once without that credential. A complete public list is fresh coverage and is not stored as the token's representation. A draft or a row without a tag no longer discards the rest of the page. A 304 whose cached document cannot be read is fetched once without the validator. A feed that cannot finish before the cycle deadline is left cached and is not counted as another failed check.
- The setup page can send one test alert after a local helper has established the conversation, and an independent recipient decrypts that alert. The browser check with no helper still sends nothing.
- The catalog seal key custody steps are recorded. The key opens sealed credential backups, a replacement does not open the previous ciphertext, and the production key was not read or replaced.
- The catalog page can prepare, qualify, commit, or cancel a Marmot roster transition. The helper or the sender authority still applies the cryptographic rules. A direct conversation is refused. The answer omits secrets, welcomes, and message bodies. The previous conversation stays active until commit.
- A hosted probe grant names the one target it may be sent to. A repeated grant rejects the allowlist, and an instance-wide grant has to say `*` explicitly.
- A NIP-17 operation is sealed with the sender configured when it is queued. A later sender does not encrypt a row that has no gift wrap, and a stored gift wrap keeps the sender that sealed it.
- A hosted stack can be applied, inspected, upgraded, restored, and destroyed through an account the caller supplies. The dry run still writes nothing. A name or id of the production Worker, D1 database, or Marmot namespace is refused before any create or delete. Restore writes only the caller's isolated target, and a conversation or a stale cryptographic snapshot is still refused. A hosted install keeps check history for 14 days. A trusted install still keeps it for 7.
- The Marmot lockfiles resolve `ecdsa` 0.17.1. That release corrects P-521 prehash signing in 0.17.0, which reused an RFC 6979 nonce and could disclose the private key. These lockfiles do not link `p521`.
- A configuration-only Worker version keeps the source revision of the annotated upload with the same script etag, D1 database, and Marmot namespace. A revision variable is not that proof. A different etag, a split deployment, a missing etag, or a version change while a deploy is being prepared stops the upload.
- Transport-health notices use the same recipient-bound NIP-17 key as incidents, vendor notices, and test alerts. Each authorized recipient gets its own operation. A missing, invalid, or oversized list is not queued as an unbound `nostr` key. Security notices bind Telegram, email, and webhook targets by fingerprint. Historical rows that never recorded a recipient stay `recipient_unbound` and are not guessed.
- A hosted credential grant names one purpose and, when set, one project. A sender id cannot be a target, a probe, or an enable binding. A revoked grant cannot become the active catalog through rollback. A bare id in `HOSTED_ISSUED_CREDENTIALS` is not a grant.

## 0.4.0 - 2026-12-14

Published from `67b7a1e3f83e6107ef780c6eccd31eff411a3598`. The tag was moved from `974d7f7d870c33dbe9df5cdcbc0eda4d2f092f0d` onto that commit before publication. The release build and the tagged source agree. The tag, image digests, archives, and checksums are not republished.

- Optional email can use Resend's send-email API. The body is `from`, `to`, `subject`, and `text`, the alert id is the idempotency key, and acceptance is HTTP 200 with an email id. That id is API acceptance, not mailbox delivery. The generic JSON submission stays available. A list of more than eight addresses still configures nothing, and a rejected submission is retried. No production email is sent.
- A Worker cannot read a peer certificate from its TCP socket, so `tls_expiry` stays a native check and a Cloudflare catalog that names it is rejected. Cloudflare cron triggers are not finer than one minute, and a Durable Object alarm is not added beside that cron.
- A dedicated hosted instance can be planned without creating a Worker, a database, or a Marmot namespace. The plan names separate resources, issued credential ids, and caps. Applying or deleting the stack is refused. A customer catalog is an allowlist of those ids, and TCP, DNS, certificate expiry, relay, and Blossom checks stay off. A hosted probe does not follow redirects. A Marmot conversation and a stale cryptographic snapshot are not restored. There is no billing and no invitation.
- A NIP-17 operation binds its recipient, including when the project has only one. The stored gift wrap has to name that recipient. Changing, removing, or rotating the configured recipient does not retarget a pending operation, and a historical row that never recorded a recipient is not guessed from the current list. Email, webhook, and Telegram rows bind a fingerprint of the target. A later edit does not deliver the stored alert to the new target. Marmot rows are unchanged.
- A successful scheduler row records the deployed commit. Deployment verification accepts that success only when the row names the uploaded commit, the commit landed, and the evidence was read. A missing authority check, a JSON error page, or a success from an unnamed build is not a pass.
- The external dead-man GET runs only after this invocation still holds the lease and the scheduler commit matched, and only while every monitor is inside its freshness window. A lost lease, a rejected commit, a stall, a non-2xx answer, and a timeout do not refresh it. The attempt and the acceptance are stored separately. The URL is not logged.
- A vendor commit is dropped when the catalog head is no longer the one the cycle started with, or when the monitor was edited, paused, or removed. The previous history stays. A reminder or a recovery is not written from the dropped result.
- A rejected GitHub token stays `permission_denied` when a later anonymous request succeeds. The public document may be kept. It is not complete coverage. A conditional request is sent only for the same page size and the same auth context. A 304 without that cached representation is not fresh. A smaller page is not complete coverage, and a rate limit is not retried before its reset.
- A vendor feed stores a different state for a fresh list, an unchanged list, a rejected token, a rate limit, a timeout, and a stale cached list. A 429 records `retry-after`. The dashboard does not count a stale advisory feed as healthy.
- `/readyz` names each Telegram state. An empty optional transport stays ready. A chat map or a project route without a token is `requested_but_unconfigured`. A token with a chat map that is not JSON, or a routed project without a numeric chat id, is `invalid_configuration` and is not ready. A parsed configuration with no accepted send is `configured_unverified`. A failed send is `degraded`. An emergency disable or a rejected credential is `unavailable`. The response does not include the token or a chat id. An invalid catalog file is not installed, and its error does not include a pasted key.
- The dashboard's read token can read monitors, history, uptime, maintenance, and metrics. It cannot list incidents, read failed alerts, or change an incident, an alert, or a maintenance window. A wrong token is refused on each of those routes. The overview says `operator` only for the operator token.
- Publish an existing draft release only after both architecture images match the tagged commit, the manifest lists those digests, and the archive checksums match. A published release is not replaced with `--clobber`. Release notes come from that tag's changelog section. `v0.3.0` and its artifact names stay as they are.
- Send an optional email copy of an alert. A project opts in with `NOTIFY_<PROJECT>_EMAIL`. The message is submitted to `EMAIL_SUBMIT_URL`, retried from the outbox, and a failure is recorded without the mailbox or the submission token.
- Keep a GitHub token, an `nsec`, and an authorization header out of vendor state. A failed feed stores a status class. A credential-shaped etag or feed document is not written.
- Add Discord and ntfy webhook presets. Discord receives `{"content": ...}`. ntfy receives the message as plain text with a priority. Neither preset creates a payment or sends a production test by itself.
- Add a `nostr_relay` check that reads the NIP-11 document and then one read-only subscription. The relay is healthy only after `EOSE`. An AUTH challenge is recorded and is not signed. An optional `active` check, off by default, publishes one replaceable probe with a dedicated test key at most once every 300 seconds and fetches that event. A refused publish is not fetched. The read-only check does not publish.
- Add an `esplora` check that reads the tip height, the tip hash, and that block's age. An address or transaction URL is refused before a request. A tip older than the limit is degraded. The check does not pay or look up a wallet.
- Add a `blossom` check that fetches one blob and compares its SHA-256. A missing blob and a digest mismatch are different results. An optional upload sends unique bytes to a fixture with a BUD-11 test identity, fetches them back, and deletes only when the `201` response names that identity as the only uploader. A shared blob, or a response that does not name the owner, is not deleted. The SmartFlowSocial readiness URL is unchanged.
- Name an Alby Hub Lightning backend and whether its chain source is Electrum, Esplora, or bitcoind. The chain source address is not recorded. A Cashu or Bark backend is not reported as a ready Lightning node.
- Distinguish a BTCPay Lightning outage from an on-chain processor outage. The check still does not create an invoice.
- An Alby Hub that cannot be reached is `hub_unreachable`. A hub that answered, with a node that cannot be reached, is `node_unreachable` and is not reported down. BTCPay reports `sync_lag` when the server info names a block gap. A `lightning` check is `GET /v1/getinfo` only. An `electrum` check sends `server.version` only and runs on the native runtime. Neither pays, broadcasts, or restores vendor coverage.
- A project may list up to eight NIP-17 recipients. Each receives its own gift wrap, retry, and inbox lookup. Marmot direct conversation still accepts one recipient. An explicit group uses that same list, invites each account, and does not rewrite a stored operation when the list changes.
- An explicit Marmot group can add or remove recipient accounts by opening a new conversation for the whole new roster. That conversation becomes active only after its device leaves match the roster and a test message was encrypted for that roster. The previous group and its ciphertext stay. A direct conversation does not change membership. An alert that was recorded but not encrypted is withheld. A new alert is not published to a removed account. Removing an account does not revoke a message that account already decrypted. A pending conversation migration still admits its qualification message on the candidate conversation and continues to admit alerts on the previous conversation. No production group is created and no production alert is sent.
- Pass the release smoke-test operator token into the container.

### Earlier draft, included in the published source

These items were written for `974d7f7` and are included in the published `67b7a1e` source. The published v0.3.0 image is unchanged.

- A D1 catalog publish stores its revision only while the catalog head is still the one the caller read. A publisher that loses that race writes nothing and does not delete or replace another revision.
- A check cycle commits under the catalog generation and revision captured with the configuration it is evaluating. A publication after that read does not make the stale result count.
- Rename the public product to Watchdog by NostrMash. The native binary remains `nostr-watchdog`, and the published v0.3.0 image remains `ghcr.io/nostrmash/nostr-watchdog:0.3.0`.
- Give release, advisory, and transport-failure notices the same alert frame as incidents.
- Report `0.4.0` from the product workspace. The Marmot helper workspaces stay at `0.3.0`. Those crates previously reported `1.0.0-dev` and `0.1.0`.
- Fail CI on any clippy warning.
- Install the `wasm32-unknown-unknown` target and `llvm-tools` from `rust-toolchain.toml`.
- Move the rewrite's engineering records to `docs/internal/` and add `docs/delivery-states.md` for the canonical state names.
- Fix update and security notices on Cloudflare. The Worker compared releases with a version only the update check itself wrote, so the installed BTCPay or Alby Hub version was never known. It now uses the version the health check reports, as the native binary does.
- Apply the same retention on Cloudflare as on SQLite. The Worker now removes expired no-relay-list records, keeps a feed's cache row while its rate limit is active, and ages a closed incident from its close time.
- Run the SQLite and D1 adapters from one copy of each shared SQL statement, and lint the Worker crate in CI.
- Let any catalog HTTP check set `timeoutMs`, a `liveness` fallback, and the `dependencies` a 503 body may name. The bundled Blossom monitor now uses these fields instead of code written for its monitor id, and the Cloudflare cycle budget follows the enabled checks.
- Add the `http`, `tcp`, `dns` and `tls_expiry` monitor kinds to the catalog. `http` checks a page or an endpoint without JSON predicates. `tcp` checks that a port accepts a connection. `dns` checks a record through a DNS-over-HTTPS resolver (`DNS_RESOLVER_URL`). `tls_expiry` warns before a certificate expires and runs on the native runtime only.
- Let an HTTP check set `expectedStatuses`, `bodyContains`, `maxLatencyMs` and `maxBytes`. A passing response slower than `maxLatencyMs` is `degraded`. A 401, 403, 404 or 429 that the catalog lists as expected now passes, and an expected redirect status is not followed.
- Let a monitor set `incidentOnDegraded`.
- Add a webhook transport on both runtimes. `WEBHOOKS` maps a project to an HTTPS endpoint that receives each alert as signed JSON, as a Slack message, or as a PagerDuty event that the recovery resolves. Route it with `NOTIFY_<PROJECT>_WEBHOOK` and stop it with `EMERGENCY_DISABLE_WEBHOOK`.
- Run native check cycles every 10 seconds when an enabled monitor has an interval under a minute.
- Check a monitor whose cycle starts slightly early in its interval. A cycle that started even a millisecond before the interval had passed skipped the monitor until the next cycle, so a 60-second monitor could be checked every two minutes.
- Record every check and keep daily totals. `GET /v1/monitors/<id>/history` lists a monitor's recent checks and `GET /v1/monitors/<id>/uptime` reports uptime and latency for the last 24 hours, 7, 30 and 90 days. Individual checks are kept for 7 days and daily totals for 400. This adds migration `0013_check_history.sql`: on Cloudflare, run `wrangler d1 migrations apply` before deploying, or the Worker answers `schema_not_ready`. Each check now writes two more D1 rows; set `CHECK_HISTORY=false` to stop recording.
- Add `GET /v1/incidents`, which lists open and closed incidents, and `GET /metrics`, which reports monitor, incident, outbox and scheduler state in the Prometheus text format. `STATUS_READ_TOKEN` now also reads monitor history, uptime and metrics.
- Add an operator dashboard at `/dashboard`, served by both runtimes with no external assets. It shows every monitor with its state and daily uptime and, with the operator token, acknowledges and silences incidents, requeues failed alerts and sends test alerts. `DASHBOARD_ENABLED=false` removes the page.
- Add an opt-in public status page at `/status`. `PUBLIC_STATUS_PAGE=true` turns it on, and it shows only the monitors a catalog marks `"public": true`: name, state and 90 days of uptime. `PUBLIC_STATUS_TITLE` sets its heading.
- Add `GET /v1/monitors`, which lists every catalog monitor with its current state and, with `days=90`, its daily uptime. `STATUS_READ_TOKEN` can read it.
- Page a second webhook when a critical incident stays unacknowledged. `SECONDARY_WEBHOOKS` names the target for each project and `SECONDARY_PAGE_SECONDS` sets the delay. The page is sent once, an acknowledgement prevents it, a silence postpones it, and the recovery goes to the same target.
- Add maintenance windows. `POST /v1/monitors/<id>/maintenance` stops the checks of one monitor for a set time, `GET /v1/maintenance` lists the windows and `POST /v1/maintenance/<id>/end` ends one early. The dashboard starts and ends them, the status page shows `maintenance`, and `/metrics` reports `watchdog_monitor_maintenance`.
- Repeat a failed check from other locations before it counts. On Cloudflare, bind the `ProbeLocation` Durable Object and name location hints in `PROBE_LOCATIONS`. On the native runtime, name peer instances in `PROBE_PEERS` and share a `PROBE_PEER_TOKEN`; a peer answers `POST /v1/probe/<monitorId>`. `PROBE_QUORUM` sets how many locations must fail, a majority by default. A location that does not answer counts toward the failure.
- The secondary route and the maintenance windows add migration `0014_secondary_page_maintenance.sql`: on Cloudflare, run `wrangler d1 migrations apply` before deploying, or the Worker answers `schema_not_ready`.
- Record a committed Marmot conversation migration on the native runtime after an alert has been delivered. The commit succeeded in the helper but the operator route answered `migration_projection_pending`, because a delivery clears the recorded conversation id and the update required it to match.
- Reload a native catalog from `WATCHDOG_CATALOG_FILE` on `SIGHUP`. The new text is installed only after it validates; a file that cannot be read or a catalog that fails validation leaves the running catalog in place. `WATCHDOG_CATALOG` and the Cloudflare catalog still change only on restart or redeploy. Environment variables and the TOML file are not re-read.

## 0.3.0 - 2026-12-07

The first published release. The Linux amd64 image is on GHCR and attached to the GitHub release as a checksummed archive.

- Replace the TypeScript Worker with a Rust workspace. One monitoring core runs as the native `nostr-watchdog` binary on SQLite and as a Cloudflare Worker on D1.
- Make Marmot the primary alert transport, delivered to the project's WhiteNoise conversation. The native process calls the official MDK through the `watchdog-marmot` helper. On Cloudflare a Durable Object in the same Worker holds the MDK state.
- Default new Marmot conversations to direct chats, with named groups as a per-project option.
- Keep NIP-17 direct messages and Telegram as optional transports with per-project routing.
- Load projects and monitors from a version 1 JSON catalog on both runtimes.
- Escalate an open warning to critical on the same incident, and report transport health and Marmot storage capacity.
- Report watchdog state from verified observations on `/v1/status`, `/readyz`, and the diagnostics routes.
- Consolidate the production monitoring and Marmot Workers into one deployment.

## 0.2.0 - not released

This release candidate was never published or tagged. Its changes shipped as part of 0.3.0.

- Open outbound Nostr sockets with the Workers `https` WebSocket upgrade. Relay configuration stays `wss://`. `ws://` is rejected.
- Verify kind `10050` event ids and signatures before using inbox relays. Aggregate bootstrap relays and keep the newest valid event.
- When an inbox list is already stored, also read those relays for a newer kind `10050` and keep the newest valid event. Gift wraps still go only to that event's relay tags.
- Fence outbox claims, extend the lease past relay work, and retry the original gift-wrap id. Partial relay acceptance is recorded. Telegram fallback is one message per critical incident.
- Open a warning when monitoring stays inconclusive, without closing a confirmed outage on an unknown sample.
- Report watchdog health on `GET /v1/status` with contract `watchdog-status-v1`. HTTP 200 is reserved for `healthy`.
- Classify BTCPay security updates from GitHub releases, GitHub Security Advisories, and checked vendor statements. A security release without an affected range is a review warning.
- Treat public-only BTCPay health as incomplete coverage. Keep Alby Hub monitoring read-only.
- Add disabled-by-default read and publish gateway monitors. Add retention for closed incidents, accepted alerts, and dead letters.
- Keep TypeScript on 6.0.3, which is the newest stable release `typescript-eslint` 8.73 supports. Do not take the TypeScript 7 Dependabot update until the linter supports it.
- Report `alerts_disabled` when monitoring is on and `ALERTS_ENABLED=false`. HTTP 200 remains reserved for `healthy`.
- Record per-vendor update success separately from the hourly cron finishing. A failed or stale vendor check degrades `/v1/status` and does not replace the last verified advisory.
- Add optional `STATUS_READ_TOKEN` for an external status probe, and optional `/health/deep` monitors for the read and publish gateways.
- Send gateway deep probes with separate bearer secrets, and do not follow redirects on those requests.
- Treat a publish-gateway deep probe as degraded when only some configured relays open.
- Report a software release when the advisory feed is down, and keep verified vendor affected-range alerts usable during a GitHub outage.
- Report incomplete security coverage when the installed version is unknown instead of calling that check successful.
- Keep the last complete security check when only one GitHub feed is fresh. A source that stays down past a two-hour or three-attempt grace degrades `/v1/status`.
- Ignore disabled monitors, their old incidents, and their dead letters when calculating current health. A stale sample for an enabled monitor is visible on its own.
- Repeat critical outages and confirmed vulnerabilities every four hours in the staging and production templates until acknowledgement, recovery, silence, or clearance.

## 0.1.0

- Describe the Worker as a standalone monitor for any configured service.
- Split CI into validate, unit, integration, security, coverage, a dry-run build, a production dependency audit, and a secret scan.
- Add issue templates, a pull request template, Dependabot, and a pre-commit format hook.
