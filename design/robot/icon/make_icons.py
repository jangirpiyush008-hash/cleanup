"""Regenerate every file in src-tauri/icons/ from the two 1024px masters.

    cd design/robot/icon
    node compose.cjs app-icon.png amber          # macOS tile (Apple grid)
    node compose.cjs app-icon-flat.png amber flat  # full-bleed (Windows / Store)
    python3 make_icons.py

app-icon.png      -> icon.png, 32x32, 128x128(@2x), icon.iconset/*, icon.icns
app-icon-flat.png -> Square*Logo.png, StoreLogo.png, icon.ico
"""
from pathlib import Path
from PIL import Image

HERE = Path(__file__).resolve().parent
OUT = HERE.parents[2] / "src-tauri" / "icons"

mac = Image.open(HERE / "app-icon.png").convert("RGBA")
flat = Image.open(HERE / "app-icon-flat.png").convert("RGBA")


def sized(img, px):
    return img.resize((px, px), Image.LANCZOS)


def save(img, px, name):
    sized(img, px).save(OUT / name, optimize=True)


save(mac, 1024, "icon.png")
save(mac, 32, "32x32.png")
save(mac, 128, "128x128.png")
save(mac, 256, "128x128@2x.png")

iconset = OUT / "icon.iconset"
iconset.mkdir(exist_ok=True)
for base in (16, 32, 128, 256, 512):
    sized(mac, base).save(iconset / f"icon_{base}x{base}.png", optimize=True)
    sized(mac, base * 2).save(iconset / f"icon_{base}x{base}@2x.png", optimize=True)

# Pillow's ICNS writer embeds the 16..1024 PNG representations.
mac.save(OUT / "icon.icns", format="ICNS")

for px in (30, 44, 71, 89, 107, 142, 150, 284, 310):
    save(flat, px, f"Square{px}x{px}Logo.png")
save(flat, 50, "StoreLogo.png")

flat.save(OUT / "icon.ico", format="ICO",
          sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])

print("wrote", OUT)
