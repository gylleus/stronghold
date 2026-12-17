"""Contact sheet and same-width comparison of the real egui pane with mockup A."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageOps

HERE = Path(__file__).parent
OUT = HERE / "native"
STATES = ["dvalin", "replying", "answered", "history", "tova", "orrin",
          "mobile", "popout", "todo", "prompt", "lost", "unverified", "read",
          "no-receipt", "multiple-receipts", "closed"]


def sheet():
    files = [(state, theme) for state in STATES for theme in ("dark", "light")]
    cell_w, cell_h, columns = 280, 430, 4
    board = Image.new("RGB", (columns * cell_w, ((len(files) + columns - 1) // columns) * cell_h), "#dedbd5")
    draw = ImageDraw.Draw(board)
    for i, (state, theme) in enumerate(files):
        x, y = (i % columns) * cell_w, (i // columns) * cell_h
        draw.text((x + 12, y + 8), f"{state} · {theme}", fill="#1d1a15")
        with Image.open(OUT / f"{state}-{theme}.png") as source:
            thumb = ImageOps.contain(source.convert("RGB"), (cell_w - 16, cell_h - 34))
        board.paste(thumb, (x + (cell_w - thumb.width) // 2, y + 26))
    board.save(OUT / "overview.png")


def comparison():
    sources = [(HERE / "shots/a-dvalin.png", "A · selected HTML design"),
               (OUT / "dvalin-dark.png", "Real egui pane · dark"),
               (OUT / "dvalin-light.png", "Real egui pane · light")]
    images = []
    for path, _ in sources:
        with Image.open(path) as source:
            images.append(source.convert("RGB").resize((560, round(source.height * 560 / source.width)), Image.Resampling.LANCZOS))
    board = Image.new("RGB", (3 * 576, max(i.height for i in images) + 40), "#dedbd5")
    draw = ImageDraw.Draw(board)
    for index, (image, (_, label)) in enumerate(zip(images, sources)):
        draw.text((index * 576 + 8, 10), label, fill="#1d1a15")
        board.paste(image, (index * 576 + 8, 32))
    board.save(OUT / "comparison-a.png")


if __name__ == "__main__":
    sheet()
    comparison()
