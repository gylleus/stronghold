"""Capture the missing A todo reference with an isolated, headless browser."""
from pathlib import Path
import os
from playwright.sync_api import sync_playwright

root = Path(__file__).parent.resolve()
errors, requests = [], []
with sync_playwright() as pw:
    options = {"headless": True}
    if os.environ.get("PLAYWRIGHT_CHROMIUM_EXECUTABLE"):
        options["executable_path"] = os.environ["PLAYWRIGHT_CHROMIUM_EXECUTABLE"]
    browser = pw.chromium.launch(**options)
    page = browser.new_page(viewport={"width": 560, "height": 1280}, device_scale_factor=2)
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("console", lambda m: errors.append(m.text) if m.type in ("warning", "error") else None)
    page.on("request", lambda r: requests.append(r.url) if r.url.startswith(("http:", "https:")) else None)
    page.goto((root / "mockups.html").as_uri() + "#design=a&dwarf=dvalin&theme=dark&frame=pane")
    page.evaluate("document.fonts.ready")
    page.locator('[data-action="thread"][data-id="login"]').click()
    page.mouse.move(0, 0)
    page.screenshot(path=str(root / "shots/a-todo.png"))
    assert not errors, errors
    assert not requests, requests
    browser.close()
