"""Draws Legate's mark, a laurel around a serif L, in every size that the app uses. Needs Pillow.

    python scripts/logo/logo.py

Redraws the files in apps/desktop/src-tauri/icons and prints the paths for the header in
apps/ui/src/app.rs.
"""

import math
from pathlib import Path

from PIL import Image, ImageDraw

SIZE, STEPS = 32, 12
GOLD, RED, CHARCOAL, PALE = "#c9b17f", "#d6262e", "#111215", "#f2f2f2"
CENTER, RADIUS = (16, 15.6), 11.1
# Degrees from the bottom of the wreath, and the length of the leaf that starts there.
LEAVES = [(20, 7.4), (47, 7.6), (74, 7.4), (101, 7.0), (128, 6.2)]
L = [(12, 9.3), (17.6, 9.3), (17.6, 10.5), (16.1, 10.9), (16.1, 19.6), (19.3, 19.6), (20.5, 16.9),
     (21.6, 16.9), (21.3, 21.3), (12, 21.3), (12, 20.1), (13.4, 19.7), (13.4, 10.9), (12, 10.5)]


def leaf(degrees, length, side):
    """Start, tip and the two control points of a leaf that follows the wreath and leans outwards."""
    angle = math.radians(degrees)
    x, y = CENTER[0] + side * RADIUS * math.sin(angle), CENTER[1] + RADIUS * math.cos(angle)
    way = angle + math.radians(-6)
    dx, dy = side * math.cos(way), -math.sin(way)
    wide = length * 0.42
    middle = (x + dx * length * 0.45, y + dy * length * 0.45)
    return ((x, y), (x + dx * length, y + dy * length),
            (middle[0] - dy * wide, middle[1] + dx * wide), (middle[0] + dy * wide, middle[1] - dx * wide))


def curve(start, control, end):
    for step in range(STEPS + 1):
        t = step / STEPS
        yield tuple((1 - t) ** 2 * a + 2 * t * (1 - t) * b + t * t * c for a, b, c in zip(start, control, end))


leaves = [leaf(degrees, length, side) for side in (-1, 1) for degrees, length in LEAVES]


def path():
    at = lambda point: f"{point[0]:.1f} {point[1]:.1f}"
    wreath = "".join(f"M{at(a)}Q{at(c)} {at(b)}Q{at(d)} {at(a)}Z" for a, b, c, d in leaves)
    return wreath, "M" + "L".join(at(point) for point in L) + "Z"


def icon():
    big = 2048
    image = Image.new("RGBA", (big, big))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((0, 0, big - 1, big - 1), big * 0.2, fill=RED)
    edge = big * 0.045
    draw.rounded_rectangle((edge, edge, big - edge, big - edge), big * 0.16, fill=CHARCOAL)
    scale, shift = big / SIZE * 0.96, big * 0.02
    place = lambda points: [(x * scale + shift, y * scale + shift) for x, y in points]
    for a, b, c, d in leaves:
        draw.polygon(place([*curve(a, c, b), *curve(b, d, a)]), fill=GOLD)
    draw.polygon(place(L), fill=PALE)
    return image


if __name__ == "__main__":
    folder = Path(__file__).parents[2] / "apps/desktop/src-tauri/icons"
    drawn = icon()
    at = lambda size: drawn.resize((size, size), Image.LANCZOS)
    for file in folder.rglob("*.png"):
        with Image.open(file) as old:
            size = old.width
        image = at(size)
        if "ios" in file.parts:
            # iOS cuts the corners itself and allows no transparency.
            image = Image.alpha_composite(Image.new("RGBA", image.size, RED), image).convert("RGB")
        image.save(file)
    sizes = [16, 24, 32, 48, 64, 256]
    at(256).save(folder / "icon.ico", sizes=[(size, size) for size in sizes],
                 append_images=[at(size) for size in sizes[:-1]])
    at(1024).save(folder / "icon.icns")
    print(*path(), sep="\n")
