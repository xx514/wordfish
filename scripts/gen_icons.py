"""从 assets/wordfish-icon.png 生成 Tauri 所需的 PNG / ICO / ICNS 图标。

用法：python scripts/gen_icons.py
依赖：Pillow
"""
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "assets" / "wordfish-icon.png"
OUT = ROOT / "src-tauri" / "icons"
OUT.mkdir(parents=True, exist_ok=True)


def load_square() -> Image.Image:
    img = Image.open(SOURCE).convert("RGBA")
    box = img.getchannel("A").getbbox()
    if box is None:
        raise RuntimeError("图标源文件完全透明")
    cropped = img.crop(box)
    # 裁成正方形，保留四角透明圆角
    side = max(cropped.size)
    square = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    square.paste(cropped, ((side - cropped.width) // 2, (side - cropped.height) // 2))
    return square


def resize(base: Image.Image, size: int) -> Image.Image:
    return base.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    base = load_square()
    for size in (32, 128, 256, 512):
        resize(base, size).save(OUT / f"{size}x{size}.png")
    resize(base, 256).save(OUT / "128x128@2x.png")
    resize(base, 256).save(
        OUT / "icon.ico",
        format="ICO",
        sizes=[(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    resize(base, 512).save(OUT / "icon.icns", format="ICNS")
    print("WordFish icons generated in", OUT)


if __name__ == "__main__":
    main()
