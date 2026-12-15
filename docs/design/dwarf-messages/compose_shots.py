"""Combine the three unaltered 2x pane captures into the comparison sheet."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
shots = HERE / 'shots'
images = [Image.open(shots / f'{key}-dvalin.png').convert('RGB') for key in 'abc']
w, h = images[0].size
sheet = Image.new('RGB', (w * 3 + 64, h + 100), '#0d0c0a')
draw = ImageDraw.Draw(sheet)
font = ImageFont.load_default(size=28)
small = ImageFont.load_default(size=20)
for i, (name, image) in enumerate(zip(['A  Inbox', 'B  Stream', 'C  Now and before'], images)):
    x = i * (w + 16) + 16
    draw.text((x + 16, 20), name, fill='#f2eee6', font=font)
    if i == 2:
        draw.text((x + 16, 56), 'Recommended', fill='#f0bd5e', font=small)
    sheet.paste(image, (x, 84))
sheet.save(shots / 'overview.png')
print(f'overview.png: {sheet.width} x {sheet.height}')
