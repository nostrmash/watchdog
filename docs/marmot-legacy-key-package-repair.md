# Legacy Marmot KeyPackage repair

The retired canonical operation still owns its historical identity. Scheduled maintenance authenticates that fact and verifies absence of `key-package:recovery` before generating a new KeyPackage under the existing account identity. It retains the private bundle of the original KeyPackage, existing groups and the authenticated tombstone. The repair commits through the ordinary legacy transaction before sending to a relay. The shared journal insertion boundary rejects newly created non-KeyPackage publications at either reserved identity, including generated Welcomes.

After a recovery publication is accepted, subsequent maintenance republishes the same signed event while its pinned MDK lifetime and locally owned private bundle remain valid. Readiness reports an expired or unowned recovery package as unavailable. Automatic maintenance runs on the existing six-hour lease, so a newly generated package can produce at most about 120 scheduled transmissions in its 30-day lifetime. This repair does not introduce another recovery identity or rotate expired packages. Accepted canonical packages retain v0.5.1 reannouncement behavior. Each recovery attempt settles independently, with earlier acceptance preserved. Journal trim protects the canonical or recovery publication. The 1,500,000-byte legacy snapshot limit and the 128-entry journal ceiling still apply. Repair can fail safely if the account has exhausted those limits and no safely retireable slot is available.

The old canonical snapshot encoded a synthetic transport ID for KeyPackage publications. Its tombstone can preserve that existing historical ID without recovering the old signed event. New preparations associate the actual signed event ID with their transport record. The original signed event and any existing private bundle are neither regenerated nor overwritten by repair.

## Rehearsal

Build the optimized Marmot bundle on the candidate and on a separate checkout of the deployed v0.5.1 revision `b12f4d125c8bcc360a4f263a43c2f79c459617e0`. Install the lockfile-pinned Node dependencies in each worker directory and run `./build-release.sh`. With production credentials unset, point the test at the baseline worker directory and run from the candidate root.

```sh
export MARMOT_LEGACY_KEY_PACKAGE_WORKER=/path/to/v0.5.1/crates/watchdog-marmot-worker/worker
cargo test --locked --manifest-path crates/watchdog-marmot-worker/Cargo.toml \
  -p marmot-worker-interop --test workerd_conversation \
  legacy_key_package_repairs_real_retirement_across_distinct_builds \
  -- --ignored --exact --test-threads=1
```

The test creates and retires a canonical publication through v0.5.1 workerd, verifies that its scheduler command fails, and runs the same command against current legacy state using the repair build. It checks transactional failure before relay send, relay publication, exact reannouncement after restart, successful use of the original private bundle through a delayed Welcome, and established-peer decryption after switching back to v0.5.1. The older code can reopen the current MWDO state. It still has the old maintenance and retirement rules, so an extended stay on that version can make the live KeyPackage unavailable again.

## Production procedure

Use the [published-release workflow](deployment.md#cloudflare-production) after review and exact qualified CI. Verify the live Worker version, the expected account identity and group, the source revision, legacy format, current capacity and fallback before a maintenance cycle exercises repair. When repair is authorized, let the existing maintenance command perform the fenced recovery. Verify that readiness observes the accepted recovery publication and the original tombstone and conversation remain intact. Inspect the same current authority if a result is ambiguous. If the recovery identity is already retired, the account holds a conflicting live identity, or capacity rejects the preparation, investigate that condition before intervention. Preserve current storage and existing identities.
