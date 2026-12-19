# Watchdog Brand Kit v1.0

Approved visual identity: **Octant + Geist**. See `Watchdog-Brand-Guidelines-v1.0.pdf` for the designed guide and `BRANDING.md` for the canonical implementation contract.

- `svg/`: transparent, outlined vector artwork; filenames name the target theme.
- `png/`: raster compatibility exports; retain SVG wherever practical.
- `favicon/`: fixed and adaptive SVG favicons, multi-resolution ICOs, 16–512px PNGs, Apple/PWA and maskable variants.
- `source/`: the exact open-licensed Geist and Geist Mono fonts, licenses, mathematical geometry and reproducible Python generator. Requires FontTools, Pillow, Inkscape and HarfBuzz. Run `python source/build_brand.py` from a copy of the kit; it rewrites generated files and creates a `qa/` directory.
- `SHA256SUMS`: checksums of the packaged files (excluding the checksum list itself).

The assets are intentionally dependency-free at runtime. No changes were made to the Watchdog repositories or production services.
