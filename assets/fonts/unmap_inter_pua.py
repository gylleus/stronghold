"""Unmaps Inter's private-use codepoints (U+E000-U+F8FF), in place, so icon chars in text fall
through to Phosphor. Glyphs, layout features and variation tables are untouched.

    uv run --no-project --with fonttools==4.68.0 python -I assets/fonts/unmap_inter_pua.py \
        assets/fonts/InterVariable.ttf
"""

import sys

from fontTools.ttLib import TTFont

PUA = range(0xE000, 0xF900)
PUA_RANGE_BIT = 60  # OS/2 ulUnicodeRange: Private Use Area

path = sys.argv[1]
font = TTFont(path)
removed = set()
for table in font["cmap"].tables:
    for c in [c for c in getattr(table, "cmap", {}) if c in PUA]:
        del table.cmap[c]
        removed.add(c)
font["OS/2"].ulUnicodeRange2 &= ~(1 << (PUA_RANGE_BIT - 32))
font.save(path)
print(f"{path}: unmapped {len(removed)} private-use codepoints")
