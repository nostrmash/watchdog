# Contributing

Work happens on a branch. Cloudflare Workers Builds deploys the Rust Worker and its Marmot Durable Object from `main`. Use `pnpm dev` to run the compiled Rust Worker locally and `pnpm test` for the Rust workspace and Node client/tool tests. The standalone TypeScript heartbeat signer is for applications that call the watchdog.

```bash
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The operator console is built from `frontend/` before the Rust crate embeds it. See [docs/frontend.md](docs/frontend.md).

`sh scripts/check-all.sh` runs these and the other CI checks across all three workspaces in one pass.

The handlers and D1 adapter in `watchdog-worker` build only for `wasm32`. Lint them with `cargo clippy -p watchdog-worker --target wasm32-unknown-unknown -- -D warnings`. Put a Worker decision that needs neither D1 nor the Workers runtime in `crates/watchdog-worker/src/logic`, which also builds for the host, and test it there. The MDK probe is `probes/mdk-engine` and is not part of the workspace.

Do not add a homemade MLS, NIP-44, or push-token implementation. If MDK needs a change, keep it as a small patch against the pinned revision and describe it in `docs/mdk-compatibility.md`.

Keep Wrangler secrets, `.dev.vars`, `.setup-secrets.json`, and operational backups out of Git and logs.

The license is the Unlicense. Do not add a dependency whose license `deny.toml` rejects without explaining the exception.

## Brand assets

The approved Octant + Geist artwork and the Precision Console guidelines are in [`brand/`](brand/) and [`brand/BRANDING.md`](brand/BRANDING.md). Files in that directory are the canonical, unmodified v1.0 kit; `SHA256SUMS` records the packaged files. The `dark` and `light` suffixes refer to the target UI theme, not the artwork color.

Use the endorsed `svg/watchdog-lockup-{dark,light}.svg` for dashboard and setup headers and documentation, and `svg/watchdog-compact-{dark,light}.svg` for tight navigation. Use `favicon/favicon.svg` for an adaptive favicon or the matching fixed-theme SVG and ICO for an explicit theme; the kit also contains the legacy ICO, Apple touch, PWA-compatible and maskable icon assets. The 16px micro mark intentionally omits the inner octagonal band. Do not redraw approved artwork in CSS or approximate it with generic icons.

The SVG wordmarks contain outlined glyphs and need no runtime font loading. The original Geist and Geist Mono variable fonts and their respective SIL Open Font License documents are in `brand/source/`. Each font is distributed under its own OFL; the project's Unlicense does not replace those licenses. Any runtime derivatives, such as WOFF2 fonts, must retain provenance and be reproducible from the canonical fonts.

Only regenerate artwork when the owner explicitly approves a future change. Copy `brand/` outside the repository and run `python source/build_brand.py` from that copy with Python, FontTools, Pillow, Inkscape and a HarfBuzz shared library installed. The generator rewrites assets and creates a `qa/` directory; review the results against the original geometry specification and obtain approval before replacing canonical files or updating checksums.
