"""Build the offline mockup; optional --reference-root refreshes bundled Forge assets."""
import argparse
import base64
import re
from pathlib import Path
from fontTools import subset
from PIL import Image

HERE = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument('--reference-root', type=Path)
args = parser.parse_args()
source = (HERE / 'mockups.src.html').read_text()
if args.reference_root:
    root = args.reference_root
    tokens = (root / 'src/ui/tokens.rs').read_text()
    css = []
    for dark, selector in [('true', ':root'), ('false', '[data-theme="light"]')]:
        block = tokens.split(f'(Direction::Forge, {dark}) => Palette {{')[1].split('},')[0]
        entries = re.findall(r'(\w+): hex\(0x([0-9a-f]+)\)', block)
        state = tokens.split('impl StateColors')[1].split('pub fn node')[0]
        entries += [(name, d if dark == 'true' else l) for name, d, l in re.findall(r'(\w+): pick\(0x([0-9a-f]+), 0x([0-9a-f]+)\)', state)]
        css.append(selector + '{' + ''.join(f'--{n}:#{v};' for n, v in entries) + '}')
    (HERE / 'assets/tokens.css').write_text('\n'.join(css))
    for name in ['InterVariable', 'JetBrainsMono-Regular', 'Phosphor-Regular']:
        opts = subset.Options()
        opts.flavor = 'woff2'
        font = subset.load_font(str(root / f'assets/fonts/{name}.ttf'), opts)
        sub = subset.Subsetter(options=opts)
        sub.populate(text=source + ''.join(chr(i) for i in range(32, 384)) + ''.join(chr(int(code, 16)) for code in re.findall(r'\\u([0-9a-f]{4})', source)))
        sub.subset(font)
        subset.save_font(font, str(HERE / f'assets/{name}.woff2'), opts)
    image = Image.open(root / 'docs/design/mockups/shell-forge-dark.png')
    w, h = image.size
    image = image.crop((round(w*.189), round(h*.095), round(w*.700), round(h*.970)))
    image.thumbnail((780, 840))
    image.convert('RGB').save(HERE / 'assets/hold.webp', quality=68)
    for name in ['Inter-OFL.txt', 'JetBrainsMono-OFL.txt']:
        (HERE / 'assets' / name).write_text('\n'.join(line.rstrip() for line in (root / 'assets/fonts' / name).read_text().splitlines()) + '\n')
    (HERE / 'assets/LICENSES.md').write_bytes((root / 'assets/LICENSES.md').read_bytes())
for name, path in [('INTER', 'InterVariable.woff2'), ('MONO', 'JetBrainsMono-Regular.woff2'), ('ICONS', 'Phosphor-Regular.woff2'), ('HOLD', 'hold.webp')]:
    source = source.replace('{{' + name + '}}', base64.b64encode((HERE / 'assets' / path).read_bytes()).decode())
source = source.replace('{{TOKENS}}', (HERE / 'assets/tokens.css').read_text())
(HERE / 'mockups.html').write_text(source)
assert len(source.encode()) < 1_000_000
assert (HERE / 'assets/hold.webp').stat().st_size <= 150_000
print(f'Built mockups.html: {len(source.encode()):,} bytes')
