"""Builds the README images in docs/images from the popup's own renders.

    cargo run --release -p klistra -- --capture /tmp/shots
    python3 tools/readme_images.py /tmp/shots docs/images

Needs Pillow. The windows are placed on a soft backdrop with a shadow.
"""
import sys
from PIL import Image, ImageChops, ImageFilter, ImageDraw
A = B = sys.argv[1]   # the capture directory
OUT = sys.argv[2]
import os
os.makedirs(OUT, exist_ok=True)

def backdrop(w, h, glows):
    bg = Image.new('RGB', (w, h))
    px = bg.load()
    top, bot = (16, 18, 28), (8, 9, 14)
    for y in range(h):
        t = y / h
        c = tuple(int(top[i] * (1 - t) + bot[i] * t) for i in range(3))
        for x in range(w):
            px[x, y] = c
    layer = Image.new('RGB', (w, h), (0, 0, 0))
    d = ImageDraw.Draw(layer)
    for (cx, cy, r, col) in glows:
        d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=col)
    layer = layer.filter(ImageFilter.GaussianBlur(min(w, h) // 5))
    return ImageChops.add(bg, layer)

def place(canvas, win, x, y, scale=1.0):
    if scale != 1.0:
        win = win.resize((int(win.width * scale), int(win.height * scale)), Image.LANCZOS)
    a = win.split()[3]
    sh = Image.new('L', (win.width + 160, win.height + 160), 0)
    sh.paste(a, (80, 100))
    sh = sh.filter(ImageFilter.GaussianBlur(36))
    black = Image.new('RGB', sh.size, (0, 0, 0))
    canvas.paste(black, (x - 80, y - 80), sh.point(lambda v: int(v * 0.65)))
    canvas.paste(win, (x, y), win)
    return win.size

def single(name, src, out, glows, scale=1.0):
    win = Image.open(src).convert('RGBA')
    w, h = int(win.width * scale), int(win.height * scale)
    pad = 140
    c = backdrop(w + 2 * pad, h + 2 * pad, glows(w + 2 * pad, h + 2 * pad))
    place(c, win, pad, pad, scale)
    c = c.resize((c.width * 1000 // c.width, c.height * 1000 // c.width), Image.LANCZOS)
    c.save(f'{OUT}/{out}.png', optimize=True)

blue = lambda w, h: [(w * 0.2, h * 0.3, w * 0.35, (40, 70, 160)), (w * 0.85, h * 0.8, w * 0.35, (90, 40, 140))]
teal = lambda w, h: [(w * 0.8, h * 0.2, w * 0.35, (20, 110, 120)), (w * 0.15, h * 0.85, w * 0.3, (40, 60, 150))]
warm = lambda w, h: [(w * 0.8, h * 0.25, w * 0.35, (140, 60, 50)), (w * 0.2, h * 0.8, w * 0.3, (90, 40, 130))]

# Hero: the list in front, Paste as behind it on the right.
hero = Image.open(f'{A}/readme-hero-dark.png').convert('RGBA')
paste = Image.open(f'{A}/readme-paste-as-dark.png').convert('RGBA')
W, H = 2600, 1500
c = backdrop(W, H, blue(W, H))
place(c, hero, 170, 120, 0.85)
place(c, paste, 1390, 470, 0.62)
c.resize((1600, int(H * 1600 / W)), Image.LANCZOS).save(f'{OUT}/hero.png', optimize=True)

single('paste-as', f'{A}/readme-paste-as-dark.png', 'paste-as', warm)
single('search', f'{A}/readme-search-dark.png', 'search', teal)
single('picked', f'{A}/readme-picked-dark.png', 'pick-several', blue)
single('emoji', f'{A}/readme-emoji-dark.png', 'emoji', warm)
single('settings', f'{B}/settings-appearance-dark.png', 'settings', teal)
single('guide', f'{B}/onboarding-practice-dark.png', 'setup-guide', blue)

# Themes: the top of four themes in a 2 by 2 grid.
names = ['aurora', 'fjord', 'ember', 'graphite']
crops = [Image.open(f'{B}/theme-{n}-dark.png').convert('RGBA') for n in names]
cw, ch = crops[0].width, int(crops[0].height * 0.55)
crops = [im.crop((0, 0, cw, ch)) for im in crops]
mask = Image.new('L', (cw, ch), 0)
ImageDraw.Draw(mask).rounded_rectangle((0, 0, cw - 1, ch - 1), radius=40, fill=255)
gap, pad = 70, 130
W, H = 2 * cw + gap + 2 * pad, 2 * ch + gap + 2 * pad
c = backdrop(W, H, warm(W, H))
for i, im in enumerate(crops):
    im.putalpha(Image.composite(im.split()[3], Image.new('L', im.size, 0), mask))
    place(c, im, pad + (i % 2) * (cw + gap), pad + (i // 2) * (ch + gap))
c.resize((1400, int(H * 1400 / W)), Image.LANCZOS).save(f'{OUT}/themes.png', optimize=True)
print('ok')
