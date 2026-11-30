#!/usr/bin/env python3
"""Crops the kittest snapshots (demo vault) into the pictures of
docs/rust/GUIDE.md. Run after `UPDATE_SNAPSHOTS=1 cargo test -p desk-ui`:

    python3 rust/crates/desk-ui/tools/guide-shots.py

Needs Pillow. build.rs then puts the pictures GUIDE.md names into the exe.
"""
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SNAP = HERE.parent / "snapshots"
OUT = HERE.parents[3] / "docs" / "rust" / "guide"

# name: (snapshot, (left, top, right, bottom)); 308 px = the sidebar, the
# snapshots have an 8-px black frame (left, top, right).
CROPS = {
    "01-ask.png": ("screen_light_1026_eu_ask.png", (308, 8, 1272, 480)),
    "02-day.png": ("screen_light_0914_eu_similar.png", (308, 8, 1272, 1190)),
    "03-why.png": ("screen_light_0914_eu_similar.png", (308, 1270, 1272, 1720)),
    "04-evening.png": ("screen_light_0914_review.png", (308, 8, 1272, 1320)),
    "05-chat.png": ("chat_light_stream.png", (8, 8, 1272, 600)),
    "06-settings.png": ("conn_light_settings.png", (308, 8, 1272, 1000)),
    "07-diag.png": ("conn_light_diag.png", (8, 8, 1272, 920)),
    "08-wizard.png": ("conn_light_wizard_vault.png", (308, 8, 1272, 440)),
    "09-tvfix.png": ("tvfix_light_failed.png", (8, 8, 712, 242)),
    "10-report.png": ("report_light.png", (314, 123, 966, 777)),
}


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for name, (src, box) in CROPS.items():
        im = Image.open(SNAP / src).convert("RGB").crop(box)
        # 256 colours: a flat UI loses nothing visible and the file shrinks
        # ~2.5×; no dithering, so text edges stay clean.
        im = im.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
        im.save(OUT / name, optimize=True)
        print(name, im.size, (OUT / name).stat().st_size)


if __name__ == "__main__":
    main()
