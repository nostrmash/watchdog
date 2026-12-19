#!/usr/bin/env python3
"""Rebuild Watchdog runtime WOFF2 fonts from the canonical Brand Kit TTFs."""

from pathlib import Path

from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "crates" / "watchdog-engine" / "ui-assets" / "v1"
PAIRS = (
    (ROOT / "brand" / "source" / "Geist-Variable.ttf", OUT / "geist.woff2"),
    (ROOT / "brand" / "source" / "GeistMono-Variable.ttf", OUT / "geist-mono.woff2"),
)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for source, dest in PAIRS:
        font = TTFont(source)
        font.flavor = "woff2"
        font.save(dest)
        print(f"{dest.relative_to(ROOT)} {dest.stat().st_size} bytes")


if __name__ == "__main__":
    main()
