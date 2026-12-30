#!/usr/bin/env python3
"""Exercise the packaged executable against prepared fixtures."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess


def run(executable, source, expected, success=True, mode="--inspect"):
    proc = subprocess.run(
        [str(executable.resolve()), mode, str(source.resolve())],
        capture_output=True, text=True, encoding="utf-8", timeout=45,
        env={**os.environ, "RUST_BACKTRACE": "1"},
    )
    output = proc.stdout + proc.stderr
    if proc.returncode != 0 and success or proc.returncode == 0 and not success:
        raise RuntimeError(f"{mode} {source.name} failed:\n{output}")
    cursor = 0
    for value in expected:
        cursor = output.find(value, cursor)
        if cursor < 0:
            raise AssertionError(f"{mode} {source.name} missing {value!r}:\n{output}")
        cursor += len(value)
    print(f"{mode} {source.name}: pass")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("fixture_dir", type=Path)
    args = parser.parse_args()
    root = args.fixture_dir
    exe = args.executable
    run(exe, root / "rotated.jpeg", ["Jpeg · 2 × 3", "Stored dimensions: 3 × 2 px", "EXIF orientation:", "Display dimensions: 2 × 3 px"])
    run(exe, root / "rgba.webp", ["WebP", "RGBA [1, 2, 3, 128]", "Decoded pixels: Rgba8"])
    run(exe, root / "rgba.png", ["RGBA [1, 2, 3, 128]", "Aura ID 258 class 3"])
    marker = "center (2100, 2000) RGBA [34, 56, 78, 255]"
    for name, size, details in [
        ("large.png", (4200, 4000), [marker, "Aura ID 8760 class 78"]),
        ("large-mask.png", (4200, 4000), ["value 32769", "Sample depth: 16 bit", "Sample range: 0 – 32769"]),
        ("large.webp", (4200, 4000), [marker]),
        ("large-rotated.jpg", (4000, 4200), [
            "center (2000, 2100) RGBA [255, 255, 255, 255]",
            "Stored dimensions: 4200 × 4000 px", "EXIF orientation:", "Display dimensions: 4000 × 4200 px",
        ]),
    ]:
        dimensions = f"{size[0]} × {size[1]}"
        run(exe, root / name, [dimensions, *details])
        for mode, edge in [("--inspect-preview", 1920), ("--inspect-preview-low", 1280)]:
            w, h = (round(side * edge / max(size)) for side in size)
            run(exe, root / name, [f"preview: {w} × {h}", f"source {dimensions}"], mode=mode)
    for value in (1, 255, 256, 65535, 258):
        run(exe, root / f"id-{value}.png", [f"value {value}", f"Sample depth: {8 if value <= 255 else 16} bit", f"Sample range: 0 – {value}"])
    run(exe, root / "indexed.png", ["RGBA [17, 17, 17, 255]", "value 3", "Pixel type: Indexed", "Sample depth: 2 bit", "Palette entries: 4", "Distinct values: 3"])
    run(exe, root / "packed.png", ["center (5, 1)", "value 1", "Sample depth: 1 bit", "Sample range: 0 – 1"])
    run(exe, root / "ct-series", ["frame 1/3", "[-1792.0, -258.0] HU", "frame 2/3", "[-1592.0, -58.0] HU", "frame 3/3", "[-1392.0, 142.0] HU"])
    run(exe, root / "mixed-series", [
        "CT 切片", "frame 1/2", "[1.0, 1.0]", "空间投影", "frame 2/2", "[2.0, 2.0]",
        "参考图", "frame 1/2", "RGB 8 bit", "[11, 24, 39, 255]",
        "参考图", "frame 2/2", "RGB 8 bit", "[11, 24, 39, 255]",
    ])
    run(exe, root / "unsupported-color.dcm", ["暂不支持此像素格式", "YBR_FULL"], success=False)
    run(exe, root / "mr-enhanced.dcm", ["时相 1", "frame 1/4", "[108.0, 108.0]", "时相 2", "frame 1/4", "[409.0, 409.0]", "frame 4/4", "[415.0, 415.0]"])
    run(exe, root / "dx-zero-vr", ["DX", "32 × 32", "12 bits", "[0.0, 1023.0]"])
    run(exe, root / "dx-zero-vr-truncated.dcm", ["DICOM 元数据兼容读取失败"], success=False)
    run(exe, root / "cr-mono1.dcm", ["8 bits", "[0.0, 255.0]"])
    run(exe, root / "cr-jpeg-baseline.dcm", ["[0.0, 255.0]", "1.2.840.10008.1.2.4.50"])
    run(exe, root / "cr-unknown.ima", ["没有适用于此 DICOM 传输语法的像素解码器", "1.2.840.10008.9.9.9"], success=False)
    run(exe, root / "pyramid-bigtiff.tiff", ["TIFF", "3 levels", "edge: 1 × 241 · 241"])
    for name in ("single-strip.tif", "planar.tiff"):
        run(exe, root / name, ["TIFF", "1 levels", "edge: 1 × 241 · 241"])
    for suffix, codec in (("kfb", "JPEG"), ("sxs", "JP2K")):
        run(exe, root / f"tiles.{suffix}", [codec, "2 levels", "detail: 256 × 256 · 65536", "edge: 68 × 28 · 1904"])
    if (root / "ct-jpeg2000-lossy.dcm").is_file():
        run(exe, root / "ct-jpeg2000-lossy.dcm", ["1.2.840.10008.1.2.4.91"])
    slide = Path(__file__).resolve().parent / "fixtures/CMU-1-Small-Region.svs"
    if hashlib.sha256(slide.read_bytes()).hexdigest() != "ed92d5a9f2e86df67640d6f92ce3e231419ce127131697fbbce42ad5e002c8a7":
        raise ValueError(f"Unexpected checksum for {slide}")
    run(exe, slide, ["OpenSlide · aperio", "preview:", "detail:", "edge:"])


if __name__ == "__main__":
    main()
