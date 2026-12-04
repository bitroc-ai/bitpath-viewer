#!/usr/bin/env python3
"""Stage OpenSlide and third-party notices for an offline application package."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import tempfile
import urllib.request
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent.parent
VERSION = "4.0.1.2"
FILES = "https://files.pythonhosted.org/packages/"
WHEELS = {
    "macos": (
        "21/3d/2e34b800de81084dbdd5d00680d0640be2e52b6bfe309b9948e5ae75ec33",
        "macosx_11_0_universal2",
        "230cdb1e2cfa88b9f28ca8f51a7b47065b20a855ad3e7ba141cd663e5a713e8c",
        "libopenslide.1.dylib",
    ),
    "windows": (
        "45/c4/96d8b3b867ee2f304445076d700f6a1c9846614045cb299fc3f1d9bb5866",
        "win_amd64",
        "0c882f0693e4b43e187a51469bff8057de381e865765ac5508a7e1feba319116",
        "libopenslide-1.dll",
    ),
}
SOURCE = (
    FILES + "59/8b/1bf9f45af355b2679444b3452e034f133b36af69c3aa710ff5f56b440345/"
    + f"openslide_bin-{VERSION}.tar.gz",
    "83c9a4a598f3a5fe1dea83e123745e48b94ce7eab99833f04902bdf4fa0af1db",
)


def download(url, checksum):
    directory = os.environ.get("BITPATH_PACKAGE_CACHE")
    cache = Path(directory) / url.rsplit("/", 1)[-1] if directory else None
    if cache and cache.is_file():
        data = cache.read_bytes()
        if hashlib.sha256(data).hexdigest() == checksum:
            return data
    with urllib.request.urlopen(url, timeout=60) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError(f"OpenSlide checksum mismatch: {url}")
    if cache:
        cache.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(dir=cache.parent, delete=False) as tmp:
            tmp.write(data)
        Path(tmp.name).replace(cache)
    return data


def stage_native(platform, library_dir, notices):
    key, tag, digest, library = WHEELS[platform]
    wheel = f"openslide_bin-{VERSION}-py3-none-{tag}.whl"
    archive = download(f"{FILES}{key}/{wheel}", digest)
    with ZipFile(io.BytesIO(archive)) as bundle:
        (library_dir / library).write_bytes(bundle.read(f"openslide_bin/{library}"))
        for entry in bundle.infolist():
            prefix = f"openslide_bin-{VERSION}.dist-info/licenses/"
            if entry.is_dir() or not entry.filename.startswith(prefix):
                continue
            relative = PurePosixPath(entry.filename.removeprefix(prefix))
            if ".." in relative.parts or relative.is_absolute():
                raise ValueError(f"Invalid OpenSlide wheel entry: {entry.filename}")
            path = notices / "OpenSlide" / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(bundle.read(entry))
    # Include the matching source archive, including the transitive C libraries
    # and build scripts used for the combined OpenSlide binary.
    (notices / "OpenSlide" / f"openslide-bin-{VERSION}-source.tar.gz").write_bytes(download(*SOURCE))


def stage_rust(target, notices):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", target],
        cwd=ROOT,
    ))
    root = metadata["resolve"]["root"]
    packages = {pkg["id"]: pkg for pkg in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    visited = {root}
    pending = [root]
    while pending:
        node = nodes[pending.pop()]
        for dep in node["deps"]:
            if dep["pkg"] not in visited and any(kind["kind"] != "dev" for kind in dep["dep_kinds"]):
                pending.append(dep["pkg"])
                visited.add(dep["pkg"])

    lines = ["BitPath Viewer — third-party components", "", f"Target: {target}", "", "Rust crates and bundled native build inputs", ""]
    for pkg in sorted((packages[pkg] for pkg in visited - {root}), key=lambda pkg: (pkg["name"], pkg["version"])):
        label = f"{pkg['name']}-{pkg['version']}"
        lines.append(f"{label} | {pkg['license'] or 'See upstream notices'} | {pkg['repository'] or pkg['homepage'] or 'https://crates.io/crates/' + pkg['name']}")
        source = Path(pkg["manifest_path"]).parent
        for file in source.rglob("*"):
            if not file.is_file():
                continue
            if (file.name != pkg["license_file"]
                    and not re.match(r"^(licen[cs]e|copying|copyright|notice)([._-]|$)", file.name, re.I)):
                continue
            destination = notices / "Rust" / label / file.relative_to(source)
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(file, destination)
    (notices / "Components.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=WHEELS)
    parser.add_argument("target")
    parser.add_argument("library_dir", type=Path)
    parser.add_argument("notices", type=Path)
    args = parser.parse_args()
    for path in (args.library_dir, args.notices):
        path.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / "LICENSE", args.notices / "BitPath-Viewer-LICENSE.txt")
    stage_native(args.platform, args.library_dir, args.notices)
    stage_rust(args.target, args.notices)
    shutil.copyfile(ROOT / "assets" / "OFL-NotoSansCJK.txt", args.notices / "OFL-NotoSansCJK.txt")
    shutil.copyfile(ROOT / "docs" / "第三方组件.md", args.notices / "Third-party.md")


if __name__ == "__main__":
    main()
