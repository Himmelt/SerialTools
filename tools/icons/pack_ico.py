"""把渲染好的 PNG 打包成多分辨率 Windows .ico。

用法：
    python pack_ico.py <图标名> <PNG目录> <输出ico> [尺寸...]

约定：
    小尺寸（<=48）写成 32 位 BMP，保留 AND 掩码，兼容性最好；
    大尺寸写成 PNG，压缩率高且边缘更干净。
"""
from __future__ import annotations

import struct
import sys
from pathlib import Path

from PIL import Image


def bmp_entry(img: Image.Image) -> bytes:
    """把 RGBA 图转成 ICO 内嵌的 32 位 BMP（含 AND 掩码）。"""
    img = img.convert("RGBA")
    w, h = img.size
    # XOR 位图自下而上存放
    pixels = img.tobytes("raw", "BGRA")
    row_bytes = w * 4
    xor = b"".join(
        pixels[y * row_bytes : (y + 1) * row_bytes] for y in range(h - 1, -1, -1)
    )

    # AND 掩码：1bpp，每行按 4 字节对齐。这里置 0（全部由 alpha 通道决定）
    mask_row = (w + 31) // 32 * 4
    and_mask = b"\x00" * (mask_row * h)

    header = struct.pack(
        "<IiiHHIIiiII",
        40,  # biSize
        w,  # biWidth
        h * 2,  # biHeight（XOR + AND）
        1,  # biPlanes
        32,  # biBitCount
        0,  # biCompression = BI_RGB
        len(xor) + len(and_mask),
        0,
        0,
        0,
        0,
    )
    return header + xor + and_mask


def build(name: str, png_dir: Path, out_file: Path, sizes: list[int]) -> None:
    entries = []
    for size in sizes:
        png_path = png_dir / f"{name}-{size}.png"
        if not png_path.exists():
            raise SystemExit(f"缺少渲染文件: {png_path}")
        with Image.open(png_path) as img:
            if img.size != (size, size):
                raise SystemExit(f"{png_path} 尺寸不符: {img.size} != {(size, size)}")
            if size <= 48:
                data = bmp_entry(img)
            else:
                data = png_path.read_bytes()
        entries.append((size, data))

    count = len(entries)
    header = struct.pack("<HHH", 0, 1, count)
    offset = len(header) + count * 16

    dir_bytes = b""
    for size, data in entries:
        dir_bytes += struct.pack(
            "<BBBBHHII",
            0 if size >= 256 else size,
            0 if size >= 256 else size,
            0,
            0,
            1,
            32,
            len(data),
            offset,
        )
        offset += len(data)

    out_file.parent.mkdir(parents=True, exist_ok=True)
    with out_file.open("wb") as f:
        f.write(header + dir_bytes + b"".join(data for _, data in entries))

    print(f"{out_file}  ({count} 个尺寸: {', '.join(str(s) for s, _ in entries)})")


def main() -> None:
    if len(sys.argv) < 4:
        raise SystemExit("用法: python pack_ico.py <图标名> <PNG目录> <输出ico> [尺寸...]")
    name = sys.argv[1]
    png_dir = Path(sys.argv[2])
    out_file = Path(sys.argv[3])
    sizes = [int(s) for s in sys.argv[4:]] or [16, 24, 32, 48, 64, 128, 256]
    build(name, png_dir, out_file, sizes)


if __name__ == "__main__":
    main()
