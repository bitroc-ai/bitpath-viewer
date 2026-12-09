"""Build the static download page from the checked-out version and its installers."""
import argparse
import re
import shutil
from pathlib import Path
from string import Template

WEB = Path(__file__).resolve().parent
ROOT = WEB.parent
PLATFORMS = [
    ("macOS", "Apple Silicon · M 系列芯片", "Apple Silicon · M series", "aarch64-apple-darwin.dmg"),
    ("macOS", "Intel · x86_64 处理器", "Intel · x86_64", "x86_64-apple-darwin.dmg"),
    ("Windows", "64 位 · x86_64 处理器", "64-bit · x86_64", "x86_64-pc-windows-msvc-Setup.exe"),
]


def build():
    parser = argparse.ArgumentParser(description=__doc__)
    tags = parser.add_mutually_exclusive_group()
    tags.add_argument("--tag")
    tags.add_argument("--check-tag", help="validate a release tag without building the site")
    parser.add_argument("--packages", type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / "dist/site")
    args = parser.parse_args()
    version = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    tag = args.check_tag if args.check_tag is not None else args.tag
    if tag is not None:
        normalized = tag + ".0" if re.fullmatch(r"v[0-9]+\.[0-9]+", tag) else tag
        if normalized != f"v{version}" or not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", normalized):
            parser.error(f"tag must match v{version} (a zero patch may be omitted)")
        if args.check_tag is not None:
            return
    if bool(args.tag) != bool(args.packages):
        parser.error("--tag and --packages must be supplied together")

    cards = []
    for system, cpu, cpu_en, suffix in PLATFORMS:
        name = f"BitPath-Viewer-{version}-{suffix}"
        label = f'<strong>{system}</strong><small data-en="{cpu_en}">{cpu}</small>'
        if args.packages:
            source = args.packages / name
            if not source.is_file() or not source.stat().st_size:
                parser.error(f"missing or empty installer: {source}")
            destination = args.output / "downloads" / args.tag
            destination.mkdir(parents=True, exist_ok=True)
            shutil.copy2(source, destination / name)
            extension = source.suffix[1:].upper()
            cards.append(f'<a class="card" href="./downloads/{args.tag}/{name}">{label}<b data-en="Download {extension} ↓">下载 {extension} ↓</b></a>')
        else:
            cards.append(f'<div class="card">{label}<b data-en="Local preview">本地预览</b></div>')
    args.output.mkdir(parents=True, exist_ok=True)
    for name in ["style.css", "viewer.webp"]:
        shutil.copy2(WEB / name, args.output / name)
    shutil.copy2(ROOT / "assets/bitpath.png", args.output / "icon.png")
    template = Template((WEB / "index.html").read_text(encoding="utf-8"))
    page = template.substitute(tag=args.tag or f'v{version} · <span data-en="Preview">预览</span>', cards="\n".join(cards))
    (args.output / "index.html").write_text(page, encoding="utf-8")


if __name__ == "__main__":
    build()
