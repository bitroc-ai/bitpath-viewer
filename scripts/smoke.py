#!/usr/bin/env python3
"""Exercise the packaged executable against prepared fixtures."""
import argparse
import os
from pathlib import Path
import subprocess


def run(executable, source, expected, success=True):
    proc = subprocess.run(
        [str(executable.resolve()), "--inspect", str(source.resolve())],
        capture_output=True, text=True, encoding="utf-8", timeout=45,
        env={**os.environ, "RUST_BACKTRACE": "1"},
    )
    output = proc.stdout + proc.stderr
    if proc.returncode != 0 and success or proc.returncode == 0 and not success:
        raise RuntimeError(output)
    cursor = 0
    for value in expected:
        cursor = output.find(value, cursor)
        if cursor < 0:
            raise AssertionError(f"{source.name} missing {value!r}:\n{output}")
        cursor += len(value)
    print(f"{source.name}: pass")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("fixture_dir", type=Path)
    args = parser.parse_args()
    root = args.fixture_dir
    exe = args.executable
    run(exe, root / "ct-series", ["frame 1/3", "[-1792.0, -258.0] HU", "frame 2/3", "[-1592.0, -58.0] HU", "frame 3/3", "[-1392.0, 142.0] HU"])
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
    if (root / "cmu-small.svs").is_file():
        run(exe, root / "cmu-small.svs", ["OpenSlide · aperio", "preview:", "detail:", "edge:"])


if __name__ == "__main__":
    main()
