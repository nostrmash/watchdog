# Watchdog brand guidelines — v1.0

**Approved direction:** Octant + Geist · Precision Console · 19 December 2026.

Watchdog is an independently usable, NostrMash-endorsed infrastructure monitor. Its identity should feel like premium technical instrumentation: calm, precise and industrial. It inherits the warm mineral neutrals, semantic colors and typographic discipline of NostrMash-web. It should not look like a security surveillance product, a crypto exchange or a generic SaaS template.

## 1. Identity and naming

- Product name: **Watchdog** (capital W, lowercase remainder). Endorsement: **by NostrMash**; never combine the names into “NostrWatchdog.”
- Official combination: Octant mark + Geist wordmark. The mark conveys a sentinel receiving and observing multiple signals. Its geometry is an original design, not an assurance of trademark registration or clearance.
- Master mark: 64-unit grid, visible bounds 4–60; two segmented octagonal rings, four cardinal openings, central circular point. Outer band 7 units, inner 5, openings 6, center diameter 9.5. Rotate one quadrant in 90° increments. Maintain diagonal optical thickness, consistent gaps and a centered point.
- Primary lockup: visible mark 48 units; wordmark actual outline height 30; endorsement 11.5; mark-to-wordmark gap 12. The logo is intentionally smaller and the endorsement lighter than the exploration boards. Main wordmark Geist 650, subtly tightened by 8 font units of tracking; endorsement Geist 400. Glyphs are shaped and converted to paths, not editable SVG text.
- Clear space: at least 1/8 of the visible mark height on every outer side, beyond the art where required; preserve the built-in internal mark-to-type gap. Do not deform, recolor, mirror, rotate, add outlines/glow/shadows, or add decorations. Do not separate the endorsed byline from its lockup.
- Minimum recommended on-screen heights (SVG box): endorsed 48 px (prefer 56–64); compact 28 px (prefer 32–44); standalone master mark 24 px; micro mark at 16 px. At 16 px the optimized mark deliberately drops the inner band but retains the four-part octagonal silhouette and center point. Use full master at 24+ px. Adaptive and fixed-theme browser SVG favicons use the simplified mark to stay legible in small browser chrome; the multi-size ICO and PNG series use the master at 24px and above.

## 2. Theme assets and colors

`dark`/`light` filenames indicate the **target UI theme**, not the color of the mark. The primary logos have transparent backgrounds. Use dark-theme cream ink on graphite; light-theme graphite ink on mineral off-white. Do not use status green, amber or red as permanent logo colors. Do not infer the browser's preferred theme when the app has an explicit theme selection; show the matching fixed-theme lockup.

| Role | Dark | Light |
|---|---|---|
| Background | `#191918` | `#E8E7E2` |
| Sunken | `#151514` | `#DEDDD7` |
| Surface | `#21211F` | `#EFEEE9` |
| Raised | `#282825` | `#F3F1EC` |
| Border | `#383733` | `#CCCAC3` |
| Strong border | `#4B4944` | `#B4B1A9` |
| Foreground / wordmark | `#EFEDE8` | `#24231F` |
| Muted text | `#AAA69E` | `#5C5952` |
| Neutral accent | `#A39F97` | `#5F5B55` |
| Healthy, fill/accent | `#34D399` | `#059669` |
| Healthy, text | `#34D399` | `#046F50` |
| Warning, fill/accent | `#FBBF24` | `#D97706` |
| Warning, text | `#FBBF24` | `#92400E` |
| Critical, fill/accent | `#F87171` | `#DC2626` |
| Critical, text | `#F87171` | `#991B1B` |

Use dark/light text colors on appropriate backgrounds, and verify WCAG 2.2 AA in the implemented UI. Pair color with text/icon meaning; gray means unknown/no data/disabled, not failed. Do not use a colored metric as the sole status carrier.

## 3. Typography and interface character

- **Geist** is Watchdog's primary type family: 400 body, 500–600 controls/labels, 600–650 headings. The official wordmark uses outlined Geist 650; the byline uses outlined Geist 400.
- **Geist Mono** for tabular telemetry, identifiers, timestamps, latency, percentages, and diagnostic values. Keep prose and service names in Geist Sans. Bricolage Grotesque remains a NostrMash Explorer display face; it is not the Watchdog wordmark.
- Suggested scale: 24–28 px page headings, 16–18 px section titles, 13–14 px rows and labels, 12 px secondary metadata; never reduce text merely to fit an overflowing layout. 4/8 px spacing grid, 4–8 px control radii, 1 px dividers, almost no shadows. 32–40 px desktop row rhythm, comfortable touch targets (44 px preferred) and responsive mobile layouts.
- **Precision Console**: content before containers; one dominant exception or state per view. Compact collapsible sidebar, direct navigation, responsive detail pages, exception-first overview, tables before card grids. Use sharper industrial geometry and disciplined monospaced evidence; avoid theatrical terminal styling, scanlines, neon, gradients, pill soup, or nested cards.
- Status is evidence: distinguish healthy services from monitoring coverage/Watchdog health. Relay acceptance is not physical phone delivery. Never present stale results as live; use explicit unknown/stale/disabled/maintenance states and accessible labels. Acknowledge is not resolve. Neutral primary actions, semantic colors only for actual status and dangerous actions.
- Charts must have a defined measure, period, units, and real samples; show missing data honestly. No fabricated aggregations, charts or decorative metrics. Prefer compact latency series and meaningful uptime intervals; preserve keyboard focus and layout during refresh. Both themes and mobile are first-class.

## 4. Asset selection

| Use | Asset |
|---|---|
| Brand header, README, documentation | `svg/watchdog-lockup-{dark,light}.svg` |
| Tight navigation header | `svg/watchdog-compact-{dark,light}.svg` |
| Symbol only / avatar on known surface | `svg/watchdog-mark-{dark,light}.svg` |
| 16px transparent symbol | `svg/watchdog-mark-micro-{dark,light}.svg` |
| Wordmark without mark or endorsement | `svg/watchdog-wordmark-{dark,light}.svg` |
| Browser favicon, OS-adaptive | `favicon/favicon.svg` |
| Browser favicon, explicit theme | `favicon/favicon-{dark,light}.svg` and `favicon-{dark,light}.ico` |
| Legacy favicon fallback | `favicon/favicon.ico` (dark tile; multi-size ICO) |
| Fixed-theme bitmap sizes | `favicon/watchdog-icon-{dark,light}-{16,24,32,48,64,180,192,512}.png` |
| Apple touch, PWA | `favicon/apple-touch-icon.png`, `icon-192.png`, `icon-512.png`, `icon-maskable-512.png` |
| Theme-specific maskable icon | `favicon/watchdog-maskable-{dark,light}-512.png` |
| PNG compatibility exports | `png/watchdog-{lockup,compact,wordmark,mark}-{dark,light}.png` |

SVG lockups are paths only (no font loading or external assets). Every SVG has viewBox, title and description. Use the actual fixed-theme SVG for embedded app logos; set an accessible name on the navigation link and avoid announcing duplicate logo text. Keep strict CSP, no remote font/icon/CDN dependency. In Watchdog’s existing embedded Rust UI, use trusted inline static SVG or data-URI assets; if serving same-origin icon resources, grant only the needed CSP allowance after reviewing it. Do not widen default-src, add external origins, or weaken script/style policies. Browser support for adaptive favicon style rules varies; use explicit raster/ICO fallback. PWA aliases are assets only, not a claim that Watchdog currently ships a manifest or PWA.

## 5. Production acceptance and provenance

- Review most important screens at 360, 390, 768, 1280 and 1920 px, in both themes and healthy, degraded, critical, stale and empty states.
- Test real glyph and icon rendering at 16/24/32 px and on high-DPI screens. Preserve logo proportions; use the micro mark only at browser/favicon scale.
- Source font: Geist Version 1.800, variable TTF, from [Google Fonts official distribution](https://github.com/google/fonts/tree/main/ofl/geist); included under SIL Open Font License 1.1. Font SHA-256: `73894e0448cae90a92b6c2f8732b7bb9acb7b94c418bff559dad4a18e1de9659`. Geist Mono is also included as a separate variable TTF from [its official distribution](https://github.com/google/fonts/tree/main/ofl/geistmono), SHA-256 `d00e590b8eb3a59acc329b2d044fd143ae935090b7da33199ebee27cc7de8196`. See `source/OFL.txt`, `source/OFL-Geist-Mono.txt`, `source/geometry.json`, and `source/build_brand.py` for licenses and reproducible artwork. The actual outline shapes are generated with HarfBuzz and FontTools.
- Submitted artwork is ready for integration, not yet deployed. No trademark/legal similarity clearance or visual inspection on all browser/OS combinations has been performed. Before commercial launch, undertake a trademark/brand clearance check and validate the assets in both actual runtimes.
