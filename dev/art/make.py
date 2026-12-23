#!/usr/bin/env python3
"""Draws the Steam artwork in assets/: hero, wide and tall cards, icon, blank logo.

Needs Pillow, numpy and cairosvg. Run from anywhere: python3 dev/art/make.py
The penguin drawing is penguins.png (a line drawing, white on black, as a
grey mask). The title and the BPCO cards use the single-stroke font below.
"""
import io, os
import numpy as np
import cairosvg
from PIL import Image, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, '..', '..', 'assets')
BG = '#0e141b'; WHITE = '#f2f7ff'
COL = {'B': '#3d9bff', 'P': '#ff4d5e', 'C': '#3ddc84', 'O': '#ffcc33'}

# Single-stroke font. Units: cap height 100, top of capitals y=0, baseline y=100.
G = {
    'B': (60, 'M0,0 V100 M0,0 H30 C50,0 56,10 56,24 C56,38 48,48 30,48 H0 M30,48 H34 C54,48 60,60 60,74 C60,90 50,100 32,100 H0'),
    'I': (8, 'M4,0 V100'),
    'G': (70, 'M68,16 C61,6 50,0 38,0 C16,0 0,22 0,50 C0,78 16,100 38,100 C54,100 68,90 68,72 V56 H42'),
    'P': (56, 'M0,100 V0 H30 C50,0 56,12 56,26 C56,42 48,52 30,52 H0'),
    'C': (68, 'M68,16 C61,6 50,0 38,0 C16,0 0,22 0,50 C0,78 16,100 38,100 C50,100 61,94 68,84'),
    'T': (56, 'M0,0 H56 M28,0 V100'),
    'U': (60, 'M2,0 V64 C2,88 14,100 30,100 C46,100 58,88 58,64 V0'),
    'R': (58, 'M0,100 V0 H30 C50,0 56,12 56,26 C56,42 48,52 30,52 H0 M30,52 L58,100'),
    'E': (50, 'M50,0 H0 V100 H50 M0,50 H44'),
    'O': (84, 'M42,0 C65,0 84,22 84,50 C84,78 65,100 42,100 C19,100 0,78 0,50 C0,22 19,0 42,0'),
    '-': (28, 'M2,52 H26'),
    ' ': (30, ''),
}
GAP = 17

def width(s): return sum(G[c][0] for c in s) + GAP * (len(s) - 1)

def text(s, x, y, scale, sw, color=WHITE):
    out = []; cx = 0
    for c in s:
        w, p = G[c]
        if p:
            out.append(f'<path transform="translate({x + cx * scale:.2f},{y:.2f}) scale({scale})" d="{p}" '
                       f'stroke="{color}" stroke-width="{sw / scale:.3f}"/>')
        cx += w + GAP
    return '\n'.join(out)

def svg(w, h, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            f'<g fill="none" stroke-linecap="round" stroke-linejoin="round">\n{body}\n</g></svg>')

def layer(svgtxt):
    return Image.open(io.BytesIO(cairosvg.svg2png(bytestring=svgtxt.encode()))).convert('RGBA')

def glow(im, radii=(4, 14), strength=(0.9, 0.55)):
    """Lines over Big Picture black, with a soft glow: two blurred copies under the sharp lines."""
    W, H = im.size
    out = Image.new('RGBA', (W, H), BG)
    for r, k in zip(radii, strength):
        small = im.resize((W // 2, H // 2), Image.LANCZOS).filter(ImageFilter.GaussianBlur(r / 2)).resize((W, H), Image.BILINEAR)
        a = np.array(small).astype(np.float32); a[..., 3] = np.clip(a[..., 3] * k, 0, 255)
        out = Image.alpha_composite(out, Image.fromarray(a.astype(np.uint8)))
    return Image.alpha_composite(out, im).convert('RGB')

def rounded(mask, up=4, blur=1.8, edge=0.5):
    """Smooths a line mask: the pixel steps and sharp corners become round, lines a touch thicker."""
    W, H = mask.size
    big = mask.resize((W * up, H * up), Image.BICUBIC).filter(ImageFilter.GaussianBlur(blur))
    a = np.asarray(big).astype(np.float32) / 255
    t = np.clip((a - (edge - 0.12)) / 0.24, 0, 1)
    t = t * t * (3 - 2 * t)
    return Image.fromarray((t * 255).astype(np.uint8)).resize((W, H), Image.LANCZOS)

def piece(im, box, scale, margin=48):
    """Cuts a glowing element out of its own full-size render (glow and all) and scales it, so the
    glow keeps the same look at any size."""
    x0, y0, x1, y1 = box
    cut = im.crop((x0 - margin, y0 - margin, x1 + margin, y1 + margin))
    return cut.resize((round(cut.width * scale), round(cut.height * scale)), Image.LANCZOS)

def hero():
    W, H = 1920, 620
    # Steam shows only a band of the hero: Big Picture's game page rows ~68-560, the desktop
    # library ~83-456 (measured from screenshots). Both elements sit around row 280, inside both.
    mid = 280
    # Title at its original size and glow, then scaled to two thirds; centred at 1/3 of the width.
    a1, a2 = 'BIG PICTURE', 'CO-OP'
    s1 = 0.98; s2 = s1 * width(a1) / width(a2); gap = 66
    th = 100 * s1 + gap + 100 * s2
    t = glow(layer(svg(W, H, text(a1, 120, 140, s1, 5.5) + '\n' + text(a2, 120, 140 + 100 * s1 + gap, s2, 8.5))))
    title = piece(t, (120 - 5, 140 - 5, 120 + width(a1) * s1 + 5, 140 + th + 5), 2 / 3)
    # The drawing at its original size, lines lightly smoothed, with glow; scaled to 0.7 and
    # centred at 2/3 of the width.
    src = Image.open(os.path.join(HERE, 'penguins.png')).convert('L')
    lines = rounded(src)
    white = Image.new('RGBA', (W, H), WHITE); white.putalpha(lines)
    d = glow(white)
    box = src.point(lambda v: 255 if v > 127 else 0).getbbox()
    drawing = piece(d, box, 0.7)
    out = Image.new('RGB', (W, H), BG)
    for im, cx in ((title, W / 3), (drawing, W * 2 / 3)):
        out.paste(im, (round(cx - im.width / 2), round(mid - im.height / 2)))
    return out

def grid(W, H, sw_line, letter_h, sw_letter):
    body = f'<path d="M{W / 2},{H * 0.06} V{H * 0.94} M{W * 0.06},{H / 2} H{W * 0.94}" stroke="{WHITE}" stroke-width="{sw_line}"/>'
    for i, ch in enumerate('BPCO'):
        cx = W / 4 + (i % 2) * W / 2; cy = H / 4 + (i // 2) * H / 2
        sc = letter_h / 100; w = G[ch][0] * sc
        body += '\n' + text(ch, cx - w / 2, cy - letter_h / 2, sc, sw_letter, COL[ch])
    return layer(svg(W, H, body))

if __name__ == '__main__':
    hero().save(os.path.join(OUT, 'steam-hero-1920x620.png'))
    glow(grid(920, 430, 3.5, 112, 9)).save(os.path.join(OUT, 'steam-wide-920x430.png'))
    glow(grid(600, 900, 4, 215, 14)).save(os.path.join(OUT, 'steam-portrait-600x900.png'))
    glow(grid(256, 256, 3, 70, 7), radii=(2, 6)).save(os.path.join(OUT, 'icon-256.png'))
    # The title is part of the hero, so Steam's logo layer stays empty.
    Image.new('RGBA', (16, 16), (0, 0, 0, 0)).save(os.path.join(OUT, 'steam-logo.png'))
