# Dashboard qualification fixtures

`states.mjs` builds sanitized payloads for the operator console: monitors, incidents, deliveries, transports, heartbeats, the catalog and alert readiness. Every name, key and address in them is invented. `FIXTURE_NAMES` lists the states. The clock is fixed at `2026-12-19T12:00:00Z`, so a fixture renders the same text on every machine.

`tests/dashboard-fixture-server.mjs` serves the embedded console with those payloads and the production Content Security Policy. A test can make the server fail a route (`fail`, answers 503), refuse a route by name (`refuse`, a status and an error code), answer HTTP 200 with a body that is not valid evidence (`malform`), or answer slowly (`delay`), and it can do each of those to one source while the others stay healthy. `WATCHDOG_UI_DIR` points the server at the interface of another commit.

## Suites

| Command                                      | What it decides                                                                                                                                                                                                                                       |
| -------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm test:tools`                            | `tests/dashboard-logic.mjs` runs the operator presentation model in `frontend/src/model` without a browser. `tests/operator-contract.mjs` checks the fixtures against `docs/operator-api-contract.json` and the Zod schemas.                           |
| `CHROME=... pnpm test:dashboard-fixtures`    | `tests/dashboard-fixture-browser.mjs` reads the rendered page for each evidence state: current, loading, last known, unavailable, partial and recovered, for incidents, delivery, alert readiness, the attention queue and Settings.                  |
| `CHROME=... pnpm test:dashboard-layout`      | `tests/dashboard-layout-browser.mjs` checks every section at 1920, 1440, 1363, 1280, 1024, 768, 390 and 320 px in both themes, and runs axe-core. axe-core is a development dependency and is never part of the page.                                 |
| `pnpm test:dashboard-playwright`             | Playwright qualifies Chromium, Firefox and WebKit against the same fixtures, including contrast, keyboard, dialogs and compact navigation. WebKit is not native Safari. `pnpm exec playwright install chromium firefox webkit` installs the browsers. |
| `sh tests/runtime/dashboard-browser.sh`      | `tests/dashboard-browser.mjs` walks the console on a real native server with its own database: sign-in, the real policy, the seven sections, a monitor detail, a maintenance confirmation and Settings.                                               |
| `CHROME=... pnpm test:dashboard-screenshots` | `tests/dashboard-screenshots.mjs` writes the screenshot matrix and `index.html` under `artifacts/dashboard-visual/`. Set `BEFORE_UI_DIR` to compare with another commit.                                                                              |
| `CHROME=... pnpm test:dashboard-perf`        | `tests/dashboard-perf.mjs` writes sizes, render and navigation times, DOM sizes, layout shift and request counts under `artifacts/perf/`.                                                                                                             |

`ONLY=<text>` runs the scenarios or views whose id contains the text.

`artifacts/` is ignored by Git. Screenshots are uploaded by the `Dashboard visual evidence` workflow on a pull request that changes the interface. Do not commit them.

## What the fixtures do not model

- The fixture server answers every write with success and changes nothing. A test that needs a changed state switches to another fixture.
- Every monitor detail in a fixture shares one stored history unless `historyBy` names the monitor.
- Times are relative to the fixed clock. The real server walk uses the real clock.

## Adding a state

Add the state to `states.mjs` and to `FIXTURE_NAMES`, then add the scenario that reads it. Assert what the page shows: the words, the tone and the accessible name. A scenario that reads the page's internal state proves nothing about what the operator sees.

`unhealthy-banner.txt` records the wording the Overview banner is expected to keep for a down monitor and for an open incident.
