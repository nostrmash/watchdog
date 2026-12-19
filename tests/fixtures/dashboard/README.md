# Dashboard qualification fixtures

These files document **expected operator-dashboard copy** for canned unhealthy states. They do not load automatically; they support manual review and future browser snapshots.

## Unhealthy overview banner (`unhealthy-banner.txt`)

When any enabled monitor is **down**, the Overview health banner should read like:

> N monitor(s) are down. Open Monitors to inspect checks and history.

When an **open incident** exists (operator token):

> N open incident(s). Review incidents and acknowledge or silence reminders.

## Unhealthy vendor security (`vendor-partial.json`)

Use with `scripts/vendor_sustained_check.py` patterns: `coverage` must be `complete` with an empty `error_code` for sustained recovery evidence. Partial coverage on the Security tab should show warn pills and stale-feed notes, not an all-clear posture row.

## Browser qualification

`tests/runtime/dashboard-browser.sh` exercises sign-in, section navigation, monitor deep links, and the Overview banner on the native fixture database. Extend that script when adding new fixed UI states rather than pulling third-party assets into the page.

`tests/fixtures/dashboard/states.mjs` builds sanitized overview, incident, delivery, and security payloads for healthy, critical, stale, coverage-gap, partial-history, missing-history, notification, paused, recovered-open, long-name, empty, many-findings, and many-monitors states. `tests/dashboard-fixture-server.mjs` serves those payloads to the embedded dashboard. `CHROME=... pnpm test:dashboard-fixtures` asserts correctness and layout against those fixtures. `CHROME=... pnpm test:dashboard-screenshots` writes review images under `artifacts/dashboard-visual/`. Those images are not committed.
