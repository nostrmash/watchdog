# Operator console

The authenticated dashboard is a React 19 and TypeScript application built with Vite. The production files are written to `crates/watchdog-engine/ui-dist` and embedded by `watchdog-engine`. The native binary, the Docker image and the Cloudflare Worker serve those files from `/assets/console/`. There is no separate frontend service and no production Node process.

Setup and the public status page stay as small inline documents. They do not share the operator React tree.

## Develop

```sh
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend build
cargo build -p watchdog-native
```

`crates/watchdog-engine/build.rs` refuses a missing or stale console. The stamp is a SHA-256 of the lockfile, HTML entry, TypeScript and Vite configuration, source files and stamp script. The Rust build recomputes that hash itself. It does not run Node, pnpm or a network install. Generated bundles are not committed. Build the console first, then compile Rust.

## Architecture

- `frontend/src/App.tsx` is the shell. It renders sign-in, loading, or the current section from the operator session.
- `frontend/src/console/operator.tsx` owns the React session state. Views read a snapshot and write through `update()`.
- `frontend/src/console/session.tsx` owns the theme preference.
- `frontend/src/console/store.tsx` owns the refresh cycle and operator actions. Reads go through TanStack Query with session-scoped keys. Section views subscribe to that cache through the shell.
- `frontend/src/console/session-op.ts` captures the session, generation and token that started a mutation or secondary read.
- `frontend/src/console/settings-data.ts` owns the catalog, readiness and installation reads, so Settings views do not import the refresh cycle.
- `frontend/src/console/` holds one module per operator section. Settings is split into services, alerts, credentials, installation and history, with the writes in `settings-actions.ts`.
- `frontend/src/model/` is the typed presentation model. It decides what evidence means. It does not fetch.
- `frontend/src/api/schemas.ts` validates critical API bodies before the page treats them as evidence.
- `docs/operator-api-contract.json` lists the keys representative operator endpoints emit. `tests/operator-contract.mjs` checks the dashboard fixtures against that list and against Zod. `crates/watchdog-engine/tests/contract.rs` checks the live handler responses. Extra keys are allowed. A missing required key fails the test.
- `frontend/src/query/` reads those validated bodies through TanStack Query, with session-scoped cache keys.
- `frontend/src/forms/` holds the Zod schemas used by React Hook Form.
- `frontend/src/ui/core.tsx` holds shared markup: tables, charts, notices and the wordmark.
- `frontend/src/ui/primitives.tsx` wraps the Base UI alert dialog and sheet used by confirmations and the compact section menu.
- `frontend/src/ui/icon.tsx` is the Lucide icon set used by the console chrome.
- The Rust API remains authoritative for monitoring, incidents, authorization and delivery.

A refresh notifies React. It does not rebuild the document underneath a field the operator is editing. The snapshot is read-only. Writes during render are rejected. Last-known nested evidence is stored as plain data, so a failed refresh cannot leave a proxy in the snapshot. `render()` remains only for a non-state redraw such as the incident timeline resize.

TanStack Query owns authenticated server state. Session-scoped keys keep one operator's answers out of the next session. The shell observes the overview, incident, delivery, catalog and section queries, and the views read those same cache entries. `refresh()` is the single owner of polling, visibility, focus, reconnect and manual refresh. Query observers do not refetch on window focus or reconnect, so one ordinary cycle does not issue the same request twice. A live overview poll does not reload the 90-day daily totals; those totals stay in their own cache entry and are merged onto the live monitors. Live monitoring freshness comes from the live overview query. A later successful historical read cannot mark a failed live refresh as current. The merged monitor projection is built once per live or historical cache change and reused by row rendering. Monitor detail and paginated history are read from the query cache. The session snapshot keeps authentication, theme, form drafts, confirmations and other UI state. A dirty catalog form still holds the layer it started from, so polling cannot rewrite the draft. Authentication and theme stay in their own providers.

The operator token stays in tab-scoped `sessionStorage` under `watchdog.token`. It is not written to `localStorage` or a cookie. Closing the tab ends that stored session. A script that can run in the tab can still read it, which is why the production policy refuses inline script and untrusted origins.

Privileged requests capture the session, generation, token and abort signal that started them. A later session never supplies a token to an earlier operation. Sign-out aborts those requests and clears session-specific UI, including drafts, undo history and cached operator data. Theme preference is kept.

## Configuration writes

A catalog write sends the revision that was current when the form or action began. An unread local revision is not treated as an authoritative absent catalog. The catalog envelope and the serialized document are validated before the response enters the query cache. A malformed document leaves the previous valid catalog in place. Background polling may observe a newer revision, but it does not advance a dirty form's expected revision. HTTP 409 does not reload and resubmit. The draft stays, the conflict panel compares the operator's values with the latest catalog, and overwrite consent is pinned to the exact reviewed revision. A successful overwrite continues the original workflow, such as closing a saved monitor form. If polling observes a further revision while that confirmation is open, the operator must review the newly observed conflict. A lost or unreadable acknowledgement is reported as possibly saved, not as unchanged.

## Policy

The dashboard policy allows the hashed theme boot script and `'self'` for the hashed console files. It does not allow `unsafe-inline` or `unsafe-eval`. Console CSS is a same-origin file. Setup and status keep their inline hashes.

The previous dashboard authorized inline scripts by hash. The React console serves the same-origin compiled files instead. Embedded asset routes serve only the files produced by the Vite build. They do not accept operator-supplied script or style content.

Base UI runs under `CSPProvider disableStyleElements`. The confirmation dialog and the compact section sheet therefore need no style nonce. Inline style attributes set later by script are not treated as a reason to weaken `style-src`. An injected `<style>` element remains blocked.

## Dependencies

Adopted: React 19.3.1, React DOM, Vite, TypeScript, Vitest, Zod, TanStack Query, React Hook Form, `@hookform/resolvers`, Lucide React, and `@base-ui/react` 1.10.0. Playwright 1.66.1 and `@axe-core/playwright` 4.14.1 are test-only dependencies for cross-browser qualification. They are not part of the embedded console.

Zod validates critical operator responses at runtime. A missing collection or a malformed row is not treated as an empty healthy list. A saved catalog document without its project or monitor collections is the same kind of failure. Zod runs in jitless mode so the strict Content Security Policy is not asked to allow `eval` or `Function`. TanStack Query owns the operator reads, session-scoped cache keys and cancellation. The presentation model still decides what missing or stale evidence means. Cached vendor feeds are stale coverage. A rejected credential or a rate limit is named as that condition. None of those states is shown as current coverage. React Hook Form owns the monitor and route forms, including dirty state and field errors. Lucide supplies the navigation and action icons. The Octant logomark, wordmark and favicon stay as the original brand assets.

The compiled console is judged by gzip transfer size. About 200 kB gzip is the initial target. 300 kB gzip is the architecture-review threshold.

Radix Dialog 1.3.6 was evaluated under the same production policy. Opening it injected a scroll-lock `<style>` element whose content depends on the measured scrollbar width, and the browser blocked that element as `style-src-elem`. A fixed hash cannot authorize that dynamic stylesheet. A per-response nonce could, but Base UI already qualifies with `disableStyleElements` and no policy change. Native buttons, inputs and the settings section links stay native.

TanStack Table and TanStack Virtual remain unused. The 90-day strip is the expensive part of a monitor row. Off-screen strips stay as a labelled placeholder and unmount again after they leave the viewport, which keeps table semantics and keyboard access without unbounded DOM growth. A 500-monitor inventory previously rendered about 57,000 DOM nodes; the deferred strips bring that figure down without virtualizing the table.

Section views read authenticated server state from the query cache. They no longer write the session snapshot or call `render()` after an interaction. Settings reads live in `settings-data.ts`, and each settings section is its own view module. The snapshot remains the owner of session and UI state.

On a narrow viewport the sidebar is replaced by a compact section menu. The current section stays named, and incident and notification badges remain visible on the collapsed trigger.

## Cross-browser and contrast qualification

The existing Chrome fixture, layout and screenshot suites stay in place. `pnpm test:dashboard-playwright` adds Playwright coverage for Chromium, Firefox and WebKit against the same sanitized fixture server. It covers sign-in and session termination, Overview, Monitors, Notifications, Settings, catalog conflicts, Base UI dialogs, compact mobile navigation, and stale or unavailable evidence, in both themes.

Playwright WebKit is not native Safari. Real Safari testing remains a separate qualification. On macOS, Playwright WebKit follows Safari's Tab behaviour: links and buttons are skipped unless the operating system keyboard-navigation setting is on. Linux CI WebKit tabs to those controls.

The Playwright scan measures text contrast at 4.5:1 and resolves the combinations axe-core previously left incomplete. Disabled controls stay exempt. Dark chip counts now use the muted text token, and the dark bad navigation badge uses a lighter red so both clear 4.5:1 on raised surfaces. Base UI's WebKit VoiceOver focus guards receive the accessible name `Dialog focus boundary`.

## Decision

React, TypeScript and Vite replace the custom DOM patcher so the operator console can be typed, tested and maintained as ordinary frontend code, while the compiled files stay inside the existing Rust deployment. Setup and status stay on the previous inline documents because they are small and do not need the operator tree.
