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
- `frontend/src/api/contracts.ts` checks that API bodies are objects before the page treats them as evidence.
- `frontend/src/ui/core.tsx` holds shared markup: tables, charts, notices and the wordmark.
- The Rust API remains authoritative for monitoring, incidents, authorization and delivery.

A refresh notifies React. It does not rebuild the document underneath a field the operator is editing.

## Policy

The dashboard policy allows the hashed theme boot script and `'self'` for the hashed console files. It does not allow `unsafe-inline` or `unsafe-eval`. Console CSS is a same-origin file. Setup and status keep their inline hashes.

## Dependencies

Adopted: React 19.3.1, React DOM, Vite, TypeScript, Vitest.

Zod was evaluated for API response checks. The full library added about 84 kB to the compiled console and pushed the existing 410 kB ceiling, so the page uses a narrow object check instead. The presentation model still decides what missing fields mean.

Not adopted: Next.js, Tailwind, Radix, Lucide, TanStack Query, TanStack Table, TanStack Virtual, React Hook Form. The console already has same-origin CSS, native tables, and forms that must survive background refresh. Those libraries would add bundle weight without replacing a current defect.

## Decision

React, TypeScript and Vite replace the custom DOM patcher so the operator console can be typed, tested and maintained as ordinary frontend code, while the compiled files stay inside the existing Rust deployment. Setup and status stay on the previous inline documents because they are small and do not need the operator tree.
