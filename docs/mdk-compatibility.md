# MDK and Cloudflare compatibility

Checked against the public repositories on 2026-11-26.

| Component                     | What this branch uses                                                                                  |
| ----------------------------- | ------------------------------------------------------------------------------------------------------ |
| MDK git                       | `https://github.com/marmot-protocol/mdk` rev `ca52a04718628f08ed76b777df9c444594074182`                |
| Crate version at that rev     | unpublished `0.20.0-dev` (`publish = false`). This is not crates.io `mdk-core` 0.8.0.                  |
| OpenMLS                       | `https://github.com/openmls/openmls` rev `6100df3fb1d8c3eeab53e349fcbd621f98c44fe2`, via the MDK pin   |
| nostr                         | `https://github.com/nostrdevkit/nostr` rev `4904ffb85f60178375a1dda659a61793f36f03b8` (`nostr` 0.45.7) |
| Linked into `nostr-watchdog`  | `nostr`, for NIP-17. Not MDK.                                                                          |
| Linked into `watchdog-marmot` | `marmot-app` and its MDK crates, in a separate Cargo workspace.                                        |

`mdk-core` 0.8.0 on crates.io is an older API. WhiteNoise current code follows the unpublished MDK tree. Nightly MarmotKit builds are deleted after about 30 days, so the git revision above is the pin, not a crates.io version.

## What upstream already separates

`cgka-engine` is generic over `StorageProvider` and has a wasm32 target (getrandom js, gloo timers, OpenMLS `js`). Its own wasm check compiles the engine, the traits, and a Nostr transport peel. It does not prove storage, a Worker, or a running group.

`storage-sqlite` and `marmot-session` use SQLCipher. `marmot-app` is where group sync, the CLI, and push notifications live. That crate also uses OpenSSL, Tokio networking, reqwest, and the filesystem. Push kinds, the 1084-byte token encoding, and gift-wrap limits are implemented there, not in a small reusable crate.

## Decision

This repository does not vendor a fork of MDK and does not reimplement MLS, NIP-44, or the push token format. Native Marmot is `watchdog-marmot`, which calls `MarmotAppRuntime` (`create_or_import_account`, `existing_direct_conversation`, `create_group_detailed`, `group_members`, `submit_text`, `local_send_status`, `catch_up_accounts`). Chat alerts stay kind 9. This branch does not claim that a phone displayed one.

The helper is not linked into `nostr-watchdog`. MDK's `rusqlite` 0.40 SQLCipher build and the operational `rusqlite` 0.37 build both set `links = "sqlite3"`. Cargo rejects that combination in one binary. Putting SQLCipher under the operational database would also stop it from opening the existing plaintext SQLite file. The helper is a local process started with `MARMOT_HELPER`. It is not a hosted gateway and it is not the Cloudflare design.

Building the helper requires the Odin compiler `dev-2026-10` (`84bc3fc`) because `marmot-app` depends on `marmot-markdown`. That is a build tool, not a runtime service.

## Cloudflare

The production Worker runs the monitoring engine and D1 scheduler alongside the per-project Marmot Durable Object. Its synchronous provider stores authenticated granular MWIL records for selected MDK/OpenMLS operations. The two migrated production accounts completed physical WhiteNoise chat and iPhone push acceptance. This evidence is specific to the Cloudflare deployment. The native helper's physical device acceptance remains a separate qualification.

The 1 GB per-account envelope was qualified with bounded operation and settlement tests on hosted Cloudflare. It is an approved operating profile for the migrated accounts, not an automatic default for every new installation. See [capacity and lifecycle](marmot-persistence-lifecycle.md) for admission, retention, recovery and compatible rollback.

## Historical native and probe evidence

The following records describe the 2026-11-26 investigation and its then-current limitations.

On 2026-11-26, with rustc 1.100.0 on `aarch64-apple-darwin`:

- `cargo build --manifest-path crates/watchdog-marmot/Cargo.toml --release` produced `crates/watchdog-marmot/target/release/watchdog-marmot` with Odin `dev-2026-10:84bc3fc`. A local process answered a health-socket ping with `{"ok":true,"pong":true}`. Import against `wss://127.0.0.1` returned `relay endpoint host is not a public address`. Import against `wss://relay.damus.io` returned `account directory lookup did not complete`.
- `cargo test --manifest-path crates/watchdog-marmot/Cargo.toml --test fixture_exchange` passed. The sender was the helper. The recipient was a second `MarmotApp` runtime. The relay was `scripts/fixture-relay.mjs` on `ws://127.0.0.1` with the helper's `--allow-loopback` flag. The recipient decrypted `watchdog fixture alert`, a kind-1059 gift wrap was addressed to the throwaway notification server, and a restart of the helper returned the same message ids.
- `cargo test --manifest-path crates/watchdog-marmot/Cargo.toml --test fixture_exchange -- --ignored whitenoise_relays_deliver_one_alert` passed in 12.41 seconds. Both throwaway accounts used `wss://relay.eu.whitenoise.chat` and `wss://relay.us.whitenoise.chat` with loopback disabled. The official recipient decrypted `watchdog public alert`. This is not a phone notification.
- `cargo check -p watchdog-worker --target wasm32-unknown-unknown` finished successfully. The watchdog Worker has been loaded in local workerd for health and readiness. Its scheduled handler has not been invoked.
- `probes/mdk-engine` still only reads `DEFAULT_MAX_PAST_EPOCHS`. The OpenMLS execution is `probes/mls-durable`.

`probes/mdk-storage` names `storage_sqlite::SqliteAccountStorage`, the only `StorageProvider` implementation in the pinned tree. It is an upstream compatibility probe, not a deployable Watchdog artifact. Its lockfile still resolves crates.io `libsqlite3-sys` 0.38.2, which `cargo audit` reports as [RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459.html). Production Marmot builds do not use that crate: they patch the same MDK `rusqlite` dependency through `crates/watchdog-sqlcipher-compat` to `libsqlite3-sys` 0.40.0. The probe stays unpatched so the published MDK storage stack can still be compiled as upstream ships it. CI audits that lockfile and records the isolated finding in `security/advisory-dispositions.json`. On 2026-11-26 `cargo check --manifest-path probes/mdk-storage/Cargo.toml --target wasm32-unknown-unknown` failed while compiling that crate's `rusqlite` dependency (`bundled-sqlcipher-vendored-openssl`):

```text
error: The target OS is "unknown" or "none", so it's unsupported by the errno crate.
 --> errno-0.3.15/src/sys.rs:8:1
```

`openssl-src` 300.6.1 was already being compiled for that target when `errno` stopped the build. The trait itself is synchronous and is implemented by `SqliteAccountStorage` only. The OpenMLS Durable Object probe does not implement this trait.

## Historical upstream observations

- A `StorageProvider` that is synchronous or Worker-friendly and does not require SQLCipher.
- Publishing the current MDK crates, or a stable tag that WhiteNoise actually ships, so the pin is not an unpublished revision.
- Moving `marmot-app` push encoding into a crate that does not depend on the CLI runtime.

The production compatible reader applies the selected patches recorded in its release manifest. The probe observations above describe the earlier upstream investigation.
