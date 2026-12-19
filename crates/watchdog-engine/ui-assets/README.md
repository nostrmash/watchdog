# Watchdog runtime UI assets

These files are the production subset of the approved Brand Kit v1.0 in `brand/`.
The full kit is not served over HTTP.

- SVG logos and favicons are byte-for-byte copies of the canonical `brand/` files.
- `v1/geist.woff2` and `v1/geist-mono.woff2` are WOFF2 derivatives of
  `brand/source/Geist-Variable.ttf` and `brand/source/GeistMono-Variable.ttf`.
- Rebuild the fonts with `python3 scripts/build-ui-fonts.py`.
- Geist and Geist Mono remain under the SIL Open Font License 1.1 in `brand/source/`.

The version prefix `/assets/v1/` is the cache key. Change it when a runtime asset changes.
