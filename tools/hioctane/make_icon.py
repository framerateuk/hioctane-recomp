# Hi-Octane Enhanced's icon: new artwork (a hover craft seen from behind, speed lines), no game graphics.
import sys
from PIL import Image, ImageDraw, ImageFilter
S = 1024
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
# background: rounded square, deep blue to violet
bg = Image.new("RGBA", (S, S))
for y in range(S):
    t = y / S
    c = (int(20 + 50 * t), int(18 + 10 * t), int(60 + 70 * t), 255)
    ImageDraw.Draw(bg).line([(0, y), (S, y)], fill=c)
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([24, 24, S - 24, S - 24], radius=200, fill=255)
img.paste(bg, (0, 0), mask)
d = ImageDraw.Draw(img)
# track: a perspective road to the horizon
hz = 430
d.polygon([(S // 2 - 30, hz), (S // 2 + 30, hz), (S - 80, S - 60), (80, S - 60)], fill=(40, 40, 52, 255))
# kerbs: orange edges
for side in (-1, 1):
    pts = [(S // 2 + side * 30, hz), (S // 2 + side * 42, hz), (S // 2 + side * (S // 2 - 60), S - 60), (S // 2 + side * (S // 2 - 110), S - 60)]
    d.polygon(pts, fill=(255, 120, 30, 255))
# speed lines on the road
for k, w in ((0.25, 6), (0.45, 10), (0.7, 16)):
    y = hz + (S - 60 - hz) * k
    d.line([(S // 2, y - 40 * k), (S // 2, y + 40 * k)], fill=(255, 210, 60, 255), width=w)
# horizon glow
glow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
ImageDraw.Draw(glow).ellipse([S // 2 - 260, hz - 90, S // 2 + 260, hz + 90], fill=(255, 140, 60, 150))
glow = glow.filter(ImageFilter.GaussianBlur(50))
img = Image.alpha_composite(img, Image.composite(glow, Image.new("RGBA", (S, S), (0, 0, 0, 0)), mask))
d = ImageDraw.Draw(img)
# the craft: a dart seen from behind, teal and white, with two fins
cx, cy = S // 2, 700
d.polygon([(cx, cy - 230), (cx + 190, cy + 90), (cx, cy + 40), (cx - 190, cy + 90)], fill=(225, 245, 240, 255))
d.polygon([(cx, cy - 230), (cx + 60, cy + 20), (cx, cy + 40), (cx - 60, cy + 20)], fill=(70, 210, 190, 255))
for side in (-1, 1):
    d.polygon([(cx + side * 120, cy - 40), (cx + side * 150, cy - 40), (cx + side * 200, cy + 120), (cx + side * 160, cy + 120)], fill=(25, 25, 35, 255))
# thrust: two glows under the craft
for side in (-1, 1):
    t = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    ImageDraw.Draw(t).ellipse([cx + side * 70 - 40, cy + 60, cx + side * 70 + 40, cy + 130], fill=(120, 220, 255, 230))
    img = Image.alpha_composite(img, t.filter(ImageFilter.GaussianBlur(12)))
out = sys.argv[1]
img.resize((256, 256), Image.LANCZOS).save(out + ".png")
img.save(out + ".ico", sizes=[(256, 256), (128, 128), (64, 64), (48, 48), (32, 32), (16, 16)])
