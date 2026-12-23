# v0.5.0 operational acceptance checklist

This checklist covers qualification before tagging **v0.5.0** and production verification after publication. Record operational evidence without secrets or private payloads. Physical delivery and paid third-party services retain their existing operator requirements.

Published baseline stays **v0.4.0** at `67b7a1e` until a new tag is deliberately published from qualified `main`.

## Automatable (CI and scripts)

| Gate                            | Command or workflow                                                                                   | Required for v0.5.0             |
| ------------------------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------- |
| Local automatable bundle        | `sh scripts/operational-acceptance.sh` (add `OPERATIONAL_ACCEPTANCE_HOSTED=1` for hosted lifecycle)   | Yes (subset); CI still required |
| Full CI on `main`               | GitHub Actions `CI` (all jobs)                                                                        | Yes                             |
| Secret scan                     | `Gitleaks`                                                                                            | Yes                             |
| Hosted operator CLI lifecycle   | `tests/runtime/hosted-lifecycle.sh` in `rust`                                                         | Yes                             |
| Setup page (native)             | `tests/runtime/setup-browser.sh native` in `native-marmot`                                            | Yes                             |
| Operator dashboard (native)     | `tests/runtime/dashboard-browser.sh` in `native-marmot`                                               | Yes                             |
| Settings, notifications, widths | Dashboard browser walk of `#settings/alerts` route draft, plus no sideways scroll from 360 to 1920 px | Yes                             |
| Setup page (Worker)             | `tests/runtime/setup-browser.sh worker` in `cloudflare-marmot`                                        | Yes                             |
| Production baseline             | Before tagging, confirm the healthy serving revision, schema, and compatible rollback version         | Yes                             |
| Production deploy               | After publication, verify `correctness: pass` on the exact released revision                          | Yes                             |
| Hosted Worker grants            | `tests/runtime/hosted-worker-grants.sh` in `workerd`                                                  | Yes                             |

Do not relax a check to ship. A skipped deploy workflow run is not an upload.

## Operator-run (no unsolicited production alerts)

| Gate                                       | Where to run                                       | Required for v0.5.0                           |
| ------------------------------------------ | -------------------------------------------------- | --------------------------------------------- |
| WhiteNoise readability and preview         | [acceptance.md](acceptance.md) § Alert readability | Document result; not automated                |
| Native WhiteNoise rehearsal                | [acceptance.md](acceptance.md) § Native            | Document result                               |
| Cloudflare WhiteNoise on production Worker | [acceptance.md](acceptance.md) § Cloudflare        | Owner authorization only                      |
| 100-send latency qualification             | [acceptance.md](acceptance.md) § 100-send          | Owner authorization only                      |
| Dead-man heartbeat                         | Set `DEADMAN_URL` on production after purchase     | Optional for v0.5.0; do not buy without owner |
| Acknowledgement links                      | Set `ACK_LINK_BASE` and `ACK_LINK_SECRET`          | Optional for v0.5.0                           |
| Email mailbox proof                        | Resend or generic SMTP to a real inbox             | Optional for v0.5.0                           |

## Evidence to capture (read-only where possible)

| Item                | What “pass” means                                                                                                                                                                                                                                                                                                                                   |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Vendor feeds        | Three consecutive complete scheduled cycles for Alby Hub and BTCPay from production cache rows (no extra GitHub fetches). Procedure: [vendor-sustained-recovery.md](vendor-sustained-recovery.md). Score hourly exports with `python3 scripts/vendor_sustained_check.py --dir <dir> --streak 3` (fixture test: `scripts/vendor-sustained.test.sh`). |
| Transport health    | No new `recipient_unbound` rows beyond the six historical terminals.                                                                                                                                                                                                                                                                                |
| Hosted beta         | No customer instance on production `watchdog`; `HOSTED_INSTANCE` unset on internal Worker.                                                                                                                                                                                                                                                          |
| First real customer | Not required for v0.5.0; commercial hosting stays deferred.                                                                                                                                                                                                                                                                                         |

## Release steps (after gates)

1. Record the healthy serving revision, deployment ID and rollback version. Complete the applicable pre-release tests and evidence checks above.
2. Complete [CHANGELOG.md](../CHANGELOG.md) **Unreleased** for v0.5.0 and tag the exact qualified commit on `main`. Keep `v0.4.0` unchanged.
3. Verify the prepared native images, checksums and draft through the [existing release workflow](deployment.md#build-and-deploy), then publish the release.
4. Confirm the production workflow reaches `correctness: pass` on the released SHA. Record the active Worker version, scheduler progress and alert readiness in [implementation-progress.md](implementation-progress.md).
