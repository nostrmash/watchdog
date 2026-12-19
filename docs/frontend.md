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

- `frontend/src/App.tsx` is the shell. It renders sign-in, loading, or the current section from the operator store.
- `frontend/src/console/store.tsx` owns the session, refresh cycle and operator actions.
- `frontend/src/console/` holds one module per operator section.
- `frontend/src/model/` is the typed presentation model. It decides what evidence means. It does not fetch.
- `frontend/src/api/schemas.ts` validates critical API bodies before the page treats them as evidence.
- `frontend/src/ui/core.tsx` holds shared markup: tables, charts, notices and the wordmark.
- The Rust API remains authoritative for monitoring, incidents, authorization and delivery.

A refresh notifies React. It does not rebuild the document underneath a field the operator is editing.

## Policy

The dashboard policy allows the hashed theme boot script and `'self'` for the hashed console files. It does not allow `unsafe-inline` or `unsafe-eval`. Console CSS is a same-origin file. Setup and status keep their inline hashes.

## Dependencies

Adopted: React 19.3.1, React DOM, Vite, TypeScript, Vitest, Zod, TanStack Query.

Zod validates critical operator responses at runtime. A missing collection or a malformed row is not treated as an empty healthy list. Zod runs in jitless mode so the strict Content Security Policy is not asked to allow `eval` or `Function`. TanStack Query owns the operator reads, session-scoped cache keys and cancellation. The presentation model still decides what missing or stale evidence means.

The compiled console is judged by gzip transfer size. About 200 kB gzip is the initial target. 300 kB gzip is the architecture-review threshold.

Not yet finished in this revision: React Hook Form, Radix primitives, Lucide icons, and a full replacement of the mutable operator store. TanStack Table and TanStack Virtual remain under evaluation against realistic inventories.

## Decision

React, TypeScript and Vite replace the custom DOM patcher so the operator console can be typed, tested and maintained as ordinary frontend code, while the compiled files stay inside the existing Rust deployment. Setup and status stay on the previous inline documents because they are small and do not need the operator tree.
