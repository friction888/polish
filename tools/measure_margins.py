"""Margins of plugin screenshots: first/last column and last row that differ from the window background.

Usage: python3 tools/measure_margins.py shot.png [...]. Pixels, at the screenshot's own scale: divide by
(window width / layout width) for points. Every Polish window should show 14 pt on all sides (DESIGN.md).
"""
import sys

from PIL import Image

for path in sys.argv[1:]:
    image = Image.open(path).convert("RGB")
    width, height = image.size
    pixels = image.load()
    background = pixels[width // 2, height - 3]
    differs = lambda pixel: sum(abs(a - b) for a, b in zip(pixel, background)) > 30
    # Skip the title area and the resize grip in the bottom-right corner.
    column_busy = lambda x: any(differs(pixels[x, y]) for y in range(60, height - 40))
    row_busy = lambda y: any(differs(pixels[x, y]) for x in range(20, width - 40))
    left = next(x for x in range(width) if column_busy(x))
    right = next(x for x in range(width - 1, -1, -1) if column_busy(x))
    bottom = next(y for y in range(height - 1, -1, -1) if row_busy(y))
    print(f"{path.split('/')[-1]:24} {width}x{height} left {left} right {width - 1 - right} bottom {height - 1 - bottom}")
