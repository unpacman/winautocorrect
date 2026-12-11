"""Draws the WinAutoCorrect icon set (original artwork, MIT OR Apache-2.0).

Design: a rounded blue tile with a white capital "A" (text) and a green check badge
(corrected) in the bottom-right corner. The "off" variant is a neutral grey tile whose badge
is a pause sign, so the two states differ by colour AND shape (readable for colour-blind
users and at 16 px). Everything is drawn from geometry, no fonts, and rendered at 8x then
downsampled, with small sizes drawn from a simplified layout so they stay crisp.

Outputs (committed): assets/icon/app.ico (16..256), tray_on.ico, tray_off.ico (16..64),
app_64.rgba (Settings window icon) and PNG previews. Run: python scripts/make_icons.py
"""
import os
from PIL import Image, ImageDraw

OUT = os.path.join(os.path.dirname(__file__), "..", "assets", "icon")
SS = 8  # supersampling factor

BLUE_TOP = (37, 99, 235)
BLUE_BOT = (29, 78, 216)
GREY_TOP = (120, 128, 140)
GREY_BOT = (96, 104, 116)
GREEN = (22, 163, 74)
AMBER = (217, 119, 6)
WHITE = (255, 255, 255)


def tile(draw, s, top, bot, radius):
    # vertical gradient inside a rounded rectangle
    mask = Image.new("L", (s, s), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, s - 1, s - 1], radius=radius, fill=255)
    grad = Image.new("RGBA", (s, s))
    gd = ImageDraw.Draw(grad)
    for y in range(s):
        t = y / max(1, s - 1)
        c = tuple(round(top[i] + (bot[i] - top[i]) * t) for i in range(3)) + (255,)
        gd.line([(0, y), (s, y)], fill=c)
    return grad, mask


def letter_a(img, x0, y0, w, h, t):
    """A geometric capital A (no font): a filled triangle with the counter and the gap
    between the legs cut out, drawn on its own layer and composited onto the tile."""
    s = img.width
    layer = Image.new("L", (s, s), 0)
    d = ImageDraw.Draw(layer)
    x1, y1 = x0 + w, y0 + h
    cx = x0 + w / 2
    flat = t * 0.55  # half-width of the flat top
    d.polygon([(x0, y1), (cx - flat, y0), (cx + flat, y0), (x1, y1)], fill=255)
    # slope of the outer edge: horizontal run per unit of height
    run = (w / 2 - flat) / h
    leg = t / (1 + run * run) ** -0.5 if False else t * (1 + run * run) ** 0.5
    bar_top = y0 + h * 0.56
    bar_bot = bar_top + t * 0.9
    # gap between the legs below the crossbar
    def inner_x(y):  # x of the inner edge of the left leg at height y
        return x0 + leg + (y1 - y) * run
    d.polygon([(inner_x(bar_bot), bar_bot), (s - inner_x(bar_bot) + (2 * cx - s), bar_bot),
               (x1 - leg, y1), (x0 + leg, y1)], fill=0)
    # counter (triangle hole above the crossbar)
    apex_in = y0 + t * 1.9
    if bar_top - apex_in > t * 0.3:
        d.polygon([(cx, apex_in), (2 * cx - inner_x(bar_top), bar_top), (inner_x(bar_top), bar_top)], fill=0)
    img.paste(Image.new("RGBA", (s, s), WHITE + (255,)), (0, 0), layer)


def badge(d, cx, cy, r, color, kind, ring):
    d.ellipse([cx - r - ring, cy - r - ring, cx + r + ring, cy + r + ring], fill=WHITE)
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=color)
    if kind == "check":
        w = r * 0.42
        pts = [(cx - r * 0.5, cy + r * 0.02), (cx - r * 0.12, cy + r * 0.4), (cx + r * 0.52, cy - r * 0.38)]
        d.line(pts, fill=WHITE, width=round(w), joint="curve")
    else:  # pause
        bw, bh = r * 0.28, r * 0.95
        for sx in (-0.3, 0.3):
            x = cx + sx * r
            d.rectangle([x - bw / 2, cy - bh / 2, x + bw / 2, cy + bh / 2], fill=WHITE)


def render(size, state):
    s = size * SS
    small = size <= 20
    top, bot = (BLUE_TOP, BLUE_BOT) if state == "on" else (GREY_TOP, GREY_BOT)
    radius = s * (0.22 if not small else 0.18)
    grad, mask = tile(None, s, top, bot, radius)
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    img.paste(grad, (0, 0), mask)
    if small:
        # simplified: bigger letter, badge overlapping the corner
        letter_a(img, s * 0.10, s * 0.12, s * 0.60, s * 0.66, s * 0.17)
        br, ring = s * 0.22, s * 0.05
        bx, by = s - br - ring * 0.2, s - br - ring * 0.2
    else:
        letter_a(img, s * 0.15, s * 0.15, s * 0.54, s * 0.60, s * 0.13)
        br, ring = s * 0.20, s * 0.04
        bx, by = s * 0.74, s * 0.74
    d = ImageDraw.Draw(img)
    badge(d, bx, by, br, GREEN if state == "on" else AMBER, "check" if state == "on" else "pause", ring)
    return img.resize((size, size), Image.LANCZOS)


def main():
    os.makedirs(OUT, exist_ok=True)
    app_sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    tray_sizes = [16, 20, 24, 32, 40, 48, 64]
    imgs = [render(sz, "on") for sz in app_sizes]
    imgs[-1].save(os.path.join(OUT, "app.ico"), sizes=[(i.width, i.height) for i in imgs], append_images=imgs[:-1])
    for state in ("on", "off"):
        t = [render(sz, state) for sz in tray_sizes]
        t[-1].save(os.path.join(OUT, f"tray_{state}.ico"), sizes=[(i.width, i.height) for i in t], append_images=t[:-1])
    # 64 px raw RGBA for the Settings window's title bar / taskbar button (no PNG decoder needed)
    with open(os.path.join(OUT, "app_64.rgba"), "wb") as f:
        f.write(render(64, "on").convert("RGBA").tobytes())
    # previews: both states at every size on a light and a dark background
    for bg in ((243, 244, 246, 255), (32, 32, 32, 255)):
        for state in ("on", "off"):
            row = Image.new("RGBA", (20 + sum(sz + 16 for sz in app_sizes), 270), bg)
            x = 10
            for sz in app_sizes:
                row.alpha_composite(render(sz, state), (x, 260 - sz))
                x += sz + 16
            row.save(os.path.join(OUT, f"preview_{state}_{'light' if bg[0] > 100 else 'dark'}.png"))
    print("written to", os.path.abspath(OUT))


if __name__ == "__main__":
    main()
