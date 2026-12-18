# An original icon for the Screamer 2 build: "S2" on a dark rounded square with an orange glow.
from PIL import Image, ImageDraw, ImageFont, ImageFilter
import sys
N = 1024
im = Image.new("RGBA", (N, N), (0, 0, 0, 0))
bg = Image.new("RGBA", (N, N), (0, 0, 0, 0))
d = ImageDraw.Draw(bg)
# vertical dark gradient
grad = Image.new("RGBA", (1, N))
for y in range(N):
    t = y / (N - 1)
    grad.putpixel((0, y), (int(40 - 25 * t), int(30 - 20 * t), int(60 - 40 * t), 255))
grad = grad.resize((N, N))
mask = Image.new("L", (N, N), 0)
ImageDraw.Draw(mask).rounded_rectangle((24, 24, N - 24, N - 24), radius=190, fill=255)
im.paste(grad, (0, 0), mask)
# orange glow behind the letters
glow = Image.new("RGBA", (N, N), (0, 0, 0, 0))
ImageDraw.Draw(glow).ellipse((170, 260, N - 170, N - 200), fill=(255, 110, 0, 150))
glow = glow.filter(ImageFilter.GaussianBlur(110))
im = Image.alpha_composite(im, Image.composite(glow, Image.new("RGBA", (N, N)), mask))
font = ImageFont.truetype("/System/Library/Fonts/Supplemental/Arial Black.ttf", 560)
text = Image.new("RGBA", (N, N), (0, 0, 0, 0))
td = ImageDraw.Draw(text)
bb = td.textbbox((0, 0), "S2", font=font)
x = (N - (bb[2] - bb[0])) / 2 - bb[0]
y = (N - (bb[3] - bb[1])) / 2 - bb[1]
td.text((x + 14, y + 18), "S2", font=font, fill=(0, 0, 0, 170))
td.text((x, y), "S2", font=font, fill=(255, 200, 40, 255))
# lean the letters forward (speed)
text = text.transform((N, N), Image.AFFINE, (1, 0.18, -0.18 * N / 2, 0, 1, 0), Image.BICUBIC)
im = Image.alpha_composite(im, text)
im.save(sys.argv[1] + ".png")
sizes = [(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)]
im.resize((256, 256), Image.LANCZOS).save(sys.argv[1] + ".ico", sizes=sizes)
