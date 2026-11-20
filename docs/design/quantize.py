"""Shrinks UI screenshots before committing them: 256-colour PNG, no dithering, in place.

Needs Pillow. With no system Pillow, use a throwaway venv outside the repo:
    python3 -m venv /tmp/q && /tmp/q/bin/pip install -q pillow
    /tmp/q/bin/python -I docs/design/quantize.py docs/design/slices/01-tokens
"""

import sys
from pathlib import Path

from PIL import Image


def main(paths):
    files = []
    for p in map(Path, paths):
        files += sorted(p.rglob("*.png")) if p.is_dir() else [p]
    for f in files:
        before = f.stat().st_size
        img = Image.open(f).convert("RGB")
        img.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).save(
            f, optimize=True
        )
        print(f"{f}: {before // 1024} KB -> {f.stat().st_size // 1024} KB")


if __name__ == "__main__":
    main(sys.argv[1:] or ["."])
