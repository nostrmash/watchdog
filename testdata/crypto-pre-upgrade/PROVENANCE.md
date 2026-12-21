# Pre-upgrade cryptographic fixtures

These fixtures are synthetic. They were not taken from production keys,
credentials, snapshots, or user content.

## Source revision

`764a7196b37facf6094735c1d2636a7da5235683`

That commit is the parent of merge `13efa95` (PR #170) and is the last
`main` revision before the direct `sha2`, `hmac`, `hkdf`, and
`chacha20poly1305` upgrades.

## Original dependency versions

Main workspace lockfile at that revision:

- `sha2` 0.10.9
- `hmac` 0.12.1
- `chacha20poly1305` 0.10.1

Marmot Worker lockfile at that revision, for the crates used here:

- `sha2` 0.10.9
- `hmac` 0.12.1
- `hkdf` 0.12.4
- `chacha20poly1305` 0.10.1

## Generation procedure

A temporary crate outside this repository depended on the pre-upgrade
`watchdog-store`, `watchdog-core`, and `mdk-do-storage` crates at
`764a719`. It called:

- `watchdog_store::seal_secret` for the catalog credential record
- `mdk_do_storage::seal` for an empty synthetic Marmot snapshot
- `watchdog_core::crypto::{sha256_hex, hmac_sha256_hex}`
- the pre-upgrade `hmac`, `hkdf`, and `chacha20poly1305` crates for the
  RFC known-answer outputs and a synthetic push HKDF/AEAD record

The generator used only the documented fixture keys and the synthetic
secret `fixture-secret`. The snapshot nonce came from the pre-upgrade
`seal` path, which already used platform randomness. The push record
stores the synthetic shared secret, nonce, and ciphertext. The derived
push key is recomputed by the current HKDF path during the test and is
not stored, because a high-entropy derived key in the fixture file is
indistinguishable from a live secret to secret scanning.

## Expected output

`fixtures.json` is the canonical pretty-printed record. Tests load that
file and require the current implementation to open or match every
recorded value.

## Integrity

See `fixtures.sha256`.
