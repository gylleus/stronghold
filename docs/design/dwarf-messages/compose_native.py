"""Contact sheet and same-width comparison of the real egui pane with mockup A."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageOps

HERE = Path(__file__).parent
OUT = HERE / "native"
STATES = ["dvalin", "replying", "answered", "history", "tova", "tova-back", "orrin",
          "mobile", "popout", "todo", "chat", "prompt", "lost", "unverified", "read",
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
    boards = []
    for state, title in [("dvalin", "Inbox"), ("replying", "Before answering"),
                         ("answered", "After answering"), ("todo", "Todo"), ("tova", "In the graveyard")]:
        sources = [(HERE / f"shots/a-{state}.png", "A · selected HTML design"),
                   (OUT / f"{state}-dark.png", "Native · dark"),
                   (OUT / f"{state}-light.png", "Native · light")]
        images = []
        for path, _ in sources:
            with Image.open(path) as source:
                images.append(source.convert("RGB").resize((560, round(source.height * 560 / source.width)), Image.Resampling.LANCZOS))
        board = Image.new("RGB", (3 * 576, max(i.height for i in images) + 56), "#dedbd5")
        draw = ImageDraw.Draw(board)
        draw.text((8, 8), title, fill="#1d1a15")
        for index, (picture, (_, label)) in enumerate(zip(images, sources)):
            draw.text((index * 576 + 8, 27), label, fill="#1d1a15")
            board.paste(picture, (index * 576 + 8, 48))
        board.save(OUT / f"comparison-a-{state}.png")
        boards.append(board)
    combined = Image.new("RGB", (boards[0].width, sum(b.height for b in boards)), "#dedbd5")
    y = 0
    for board in boards:
        combined.paste(board, (0, y))
        y += board.height
    combined.save(OUT / "comparison-a.png")


if __name__ == "__main__":
    sheet()
    comparison()
