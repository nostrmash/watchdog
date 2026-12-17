# Vendor sustained recovery (read-only)

This documents how to confirm Alby Hub and BTCPay vendor monitors have **three consecutive complete scheduled cycles** without triggering extra fetches or printing `GITHUB_TOKEN`. It is evidence for [operational-acceptance-checklist.md](operational-acceptance-checklist.md), not a live repair procedure.

## What “complete” means

For each vendor security monitor (`getAlby/hub` and `btcpayserver/btcpayserver` in production):

- `coverage` is `complete` (not `partial` or `unavailable`).
- `error_code` is empty or absent on the stored row.
- Both `releases` and `advisories` sources were refreshed in that cycle (check `vendor_checks` timestamps or scheduler success metadata, not anonymous rate-limit rows).

An hourly cycle that ends with cached advisories and `unavailable` or `timeout` does **not** count as complete.

## Read-only queries

Use the production D1 binding read path already authorized for operations (`wrangler d1 execute … --remote` with production config, or the same tables via an existing evidence export). Do not run ad-hoc GitHub API calls from this repo.

Example shape (table names match the deployed schema):

```sql
SELECT monitor_id, coverage, error_code, releases_checked_at, advisories_checked_at
FROM vendor_checks
WHERE monitor_id IN ('getAlby/hub', 'btcpayserver/btcpayserver');
```

Correlate with recent successful `vendor` scheduler finishes:

```sql
SELECT job_name, last_success_at, last_error
FROM scheduler_runs
WHERE job_name = 'vendor';
```

Record three successive hours where both monitors show complete coverage and the vendor job completed without error. If any hour is partial, restart the count after the next fully complete hour.

## When to update implementation progress

After three consecutive complete cycles are recorded (timestamps only, no payloads), update [implementation-progress.md](implementation-progress.md) row **3.6 Vendor coverage** and the acceptance table **Operationally accepted** line with the observation date. Until then, sustained recovery remains **not verified**.
