from PIL import Image, ImageDraw, ImageFilter
import math, os

base_dir = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "assets", "icons")
raw_path = os.path.join(base_dir, "paimon_raw.png")

SIZE = 512
CX = CY = SIZE // 2

def render_medallion(dot_color=None):
    img = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    # 1. Outer antique-gold compass rose star points (4 cardinal + 4 intercardinal)
    gold_hi = (232, 206, 148, 255)
    gold_mid = (200, 169, 110, 255)
    gold_dark = (128, 99, 54, 255)
    bg_dark = (23, 27, 36, 255)
    bg_ring = (34, 40, 54, 255)

    # Intercardinal points (45 deg)
    for k in range(4):
        ang = math.radians(45 + k * 90)
        tip = (CX + math.cos(ang) * 234, CY + math.sin(ang) * 234)
        left = (CX + math.cos(ang - 0.16) * 184, CY + math.sin(ang - 0.16) * 184)
        right = (CX + math.cos(ang + 0.16) * 184, CY + math.sin(ang + 0.16) * 184)
        draw.polygon([tip, left, (CX, CY)], fill=gold_mid)
        draw.polygon([tip, (CX, CY), right], fill=gold_dark)

    # Cardinal points (N/E/S/W)
    for k in range(4):
        ang = math.radians(k * 90)
        tip = (CX + math.cos(ang) * 250, CY + math.sin(ang) * 250)
        left = (CX + math.cos(ang - 0.17) * 190, CY + math.sin(ang - 0.17) * 190)
        right = (CX + math.cos(ang + 0.17) * 190, CY + math.sin(ang + 0.17) * 190)
        draw.polygon([tip, left, (CX, CY)], fill=gold_hi)
        draw.polygon([tip, (CX, CY), right], fill=gold_dark)

    # 2. Outer metallic gold bezel + inner charcoal medallion
    r_outer = 212
    draw.ellipse((CX - r_outer, CY - r_outer, CX + r_outer, CY + r_outer), fill=gold_dark)
    r_bezel = 205
    draw.ellipse((CX - r_bezel, CY - r_bezel, CX + r_bezel, CY + r_bezel), fill=gold_mid)
    r_rim_in = 191
    draw.ellipse((CX - r_rim_in, CY - r_rim_in, CX + r_rim_in, CY + r_rim_in), fill=bg_dark)

    # Subtle radial ring inside dark background
    r_halo = 178
    draw.ellipse((CX - r_halo, CY - r_halo, CX + r_halo, CY + r_halo), fill=bg_ring, outline=(200, 169, 110, 95), width=3)

    # 3. Circular-clipped Paimon portrait (scaled nicely to fill inner circle)
    paimon = Image.open(raw_path).convert("RGBA")
    bbox = paimon.getbbox()
    if bbox:
        paimon = paimon.crop(bbox)
    pw, ph = paimon.size
    target = 342
    scale = max(target / pw, target / ph)
    nw, nh = int(round(pw * scale)), int(round(ph * scale))
    paimon = paimon.resize((nw, nh), Image.Resampling.LANCZOS)

    layer = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    px = CX - nw // 2
    py = CY - nh // 2 + 8
    layer.paste(paimon, (px, py), paimon)

    mask = Image.new("L", (SIZE, SIZE), 0)
    mdraw = ImageDraw.Draw(mask)
    r_clip = 182
    mdraw.ellipse((CX - r_clip, CY - r_clip, CX + r_clip, CY + r_clip), fill=255)

    img = Image.composite(layer, img, mask)
    draw = ImageDraw.Draw(img)

    # 4. Crisp inner gold ring over portrait edge + tiny degree ticks
    draw.ellipse((CX - 184, CY - 184, CX + 184, CY + 184), outline=gold_hi, width=5)
    draw.ellipse((CX - 205, CY - 205, CX + 205, CY + 205), outline=gold_hi, width=3)

    # Optional status dot for System Tray variants
    if dot_color is not None:
        dr = 68
        dx, dy = SIZE - 92, SIZE - 92
        draw.ellipse((dx - dr - 12, dy - dr - 12, dx + dr + 12, dy + dr + 12), fill=(20, 24, 33, 255))
        draw.ellipse((dx - dr, dy - dr, dx + dr, dy + dr), fill=dot_color)

    return img

ico_sizes = [(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)]

main_img = render_medallion(None)
main_img.resize((256, 256), Image.Resampling.LANCZOS).save(os.path.join(base_dir, "app_icon.png"))
main_img.save(os.path.join(base_dir, "app.ico"), format="ICO", sizes=ico_sizes)

render_medallion((82, 196, 160, 255)).save(os.path.join(base_dir, "tray_connected.ico"), format="ICO", sizes=ico_sizes)
render_medallion((200, 169, 110, 255)).save(os.path.join(base_dir, "tray_default.ico"), format="ICO", sizes=ico_sizes)
render_medallion((235, 179, 76, 255)).save(os.path.join(base_dir, "tray_paused.ico"), format="ICO", sizes=ico_sizes)
render_medallion((218, 92, 92, 255)).save(os.path.join(base_dir, "tray_disconnected.ico"), format="ICO", sizes=ico_sizes)

print("ICONS_GENERATED_OK")
