# Vendor sustained recovery (read-only)

This documents how to confirm Alby Hub and BTCPay vendor monitors have **three consecutive complete scheduled cycles** without triggering extra fetches or printing `GITHUB_TOKEN`. It is evidence for [operational-acceptance-checklist.md](operational-acceptance-checklist.md), not a live repair procedure.

## What “complete” means

For each vendor security monitor in production:

| Monitor id     | Vendor key (upstream cache) |
| -------------- | --------------------------- |
| `sfs-alby-hub` | `getAlby/hub`               |
| `sfs-btcpay`   | `btcpayserver/btcpayserver` |

Per monitor:

- `coverage` is `complete` (not `partial` or `unavailable`).
- `error_code` is empty or absent on the stored row.
- Both `releases_checked_at` and `advisories_checked_at` are fresh for that cycle.

An hourly cycle that ends with cached advisories and `unavailable` or `timeout` does **not** count as complete.

## Read-only queries

Use the production D1 binding read path already authorized for operations (`wrangler d1 execute … --remote` with production config, or the same tables via an existing evidence export). Do not run ad-hoc GitHub API calls from this repo.

```sql
SELECT monitor_id,
       vendor,
       coverage,
       error_code,
       releases_checked_at,
       advisories_checked_at,
       releases_state,
       advisories_state,
       updated_at
FROM vendor_checks
WHERE monitor_id IN ('sfs-alby-hub', 'sfs-btcpay');
```

Correlate with the vendor scheduler job (named `updates`, not `vendor`):

```sql
SELECT job_name, last_success_at, last_finished_at, last_error
FROM scheduler_runs
WHERE job_name = 'updates';
```

Upstream cache rows (optional, no payloads in evidence notes) use keys such as `releases:getAlby/hub` and `advisories:btcpayserver/btcpayserver`.

Record three successive hours where both monitors show complete coverage and the `updates` job finished without error. If any hour is partial, restart the count after the next fully complete hour.

## Scoring exports offline

Save one JSON file per hour from the `vendor_checks` query (D1 `results` shape is fine). Then run:

```bash
python3 scripts/vendor_sustained_check.py --dir ./hourly-exports --streak 3
```

The command exits 0 only when the longest consecutive complete streak in file name order reaches three. Fixture qualification: `scripts/vendor-sustained.test.sh`.

## When to update implementation progress

After three consecutive complete cycles are recorded (timestamps only, no payloads), update [implementation-progress.md](implementation-progress.md) row **3.6 Vendor coverage** and the acceptance table **Operationally accepted** line with the observation date. Until then, sustained recovery remains **not verified**.
