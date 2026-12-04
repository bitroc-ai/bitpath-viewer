# BitPath Viewer

**English** · [简体中文](README.zh-CN.md)

BitPath Viewer is a read-only desktop app for whole-slide images (WSI), grayscale DICOM studies, and ordinary image files. It decodes and renders local files on macOS and Windows. The packaged app runs offline.

![BitPath Viewer in English showing an Aperio slide, image metadata, and the slide navigator](assets/viewer-en.webp)

## Run from source

Install stable Rust, CMake, and a C++ toolchain (Xcode Command Line Tools on macOS, or Visual Studio C++ Build Tools and the Windows SDK on Windows). From the repository root, open the bundled PNG to check your setup:

```sh
cargo run --locked -- assets/bitpath.png
```

Run `cargo run --locked` to start with an empty window. Drop a file or a DICOM study folder onto the canvas. To exercise the same readers without opening a window, run:

```sh
cargo run --locked -- --inspect assets/bitpath.png
```

For vendor slides, install OpenSlide 4. On macOS, run `brew install openslide`. On Windows, copy the OpenSlide x64 runtime DLLs, including `libopenslide-1.dll`, next to the debug executable in `target/debug/`. Release packages include the runtime.

## Open an image

| Input | What to expect |
| --- | --- |
| Whole-slide image | Open the slide file. For MRXS, VMS, and VMU, keep the companion files in their original locations. Scroll to zoom, drag to pan, or click the overview to jump to a region. The reader loads visible tiles on demand. |
| Grayscale DICOM | Open one file or drop a folder to scan it recursively. Select a series, phase, or echo in the sidebar. Scroll through slices, Shift-scroll to zoom, and right-drag to adjust window and level. The viewer displays the acquisition plane. |
| JPEG, PNG, or static WebP | Hover to inspect pixel coordinates and values. For PNG masks, select binary, class, or instance mode. Grayscale and indexed masks preserve the original sample IDs. In Aura RGB instance mode, the ID is `R * 256 + G` and the class is `B`. |

Double-click the canvas or press **F** to fit the image. Raster files and individual DICOM frames are limited to 16,777,216 pixels. DICOM objects are limited to 384 MiB. See [format coverage and known issues](docs/compatibility.md) for tested slide formats and DICOM transfer syntaxes.

## Find your way around the code

Start with [src/source.rs](src/source.rs). Both the desktop app and `--inspect` use it to open input. It routes directories to the DICOM catalog and probes files for slides, raster images, then DICOM.

| If you’re changing… | Start here |
| --- | --- |
| A slide reader, pyramid level, or tile | [src/wsi/](src/wsi/) — OpenSlide, TIFF/BigTIFF, and KFB/SXS readers |
| Study grouping, slice order, or pixel decoding | [src/dicom/](src/dicom/) — study catalog, frame geometry, and grayscale decoding |
| PNG masks, sample values, or image metadata | [src/raster.rs](src/raster.rs) and [src/raster/metadata.rs](src/raster/metadata.rs) |
| Input handling, navigation, or display | [src/app.rs](src/app.rs) for the egui interface, [src/navigator.rs](src/navigator.rs) for the overview, and [src/render.rs](src/render.rs) for rendering |

## Test and package

```sh
cargo fmt --check
cargo test --locked
```

To build an installer, install Python 3 and run [scripts/package-macos.sh](scripts/package-macos.sh) with Bash, or [scripts/package-windows.ps1](scripts/package-windows.ps1) with PowerShell 7 and NSIS. Both scripts verify the OpenSlide download and write the installer to `dist/`.

For a release, sync the package version in `Cargo.toml` and `Cargo.lock`, then push a new matching `vMAJOR.MINOR.PATCH` tag. The [release workflow](.github/workflows/packages.yml) builds Apple Silicon and Intel DMGs and a Windows x64 installer, runs pixel and slice-order checks against the packaged executables, and deploys the installers to GitHub Pages. Set the repository’s Pages source to **GitHub Actions** and allow release tags in the deployment environment. To preview the download site locally, run `python3 web/build.py` and open `dist/site/index.html`.

## License

BitPath Viewer is licensed under the [MIT License](LICENSE). Bundled third-party components carry their own licenses.

### Third-party components

Packages bundle the [OpenSlide 4.0.1 runtime](https://github.com/openslide/openslide-bin/releases/tag/v4.0.1.2), its license notices, and corresponding source archives. Cargo pins the Rust dependencies in [Cargo.lock](Cargo.lock). Native components include CharLS for JPEG-LS, OpenJPEG for JPEG 2000, and Little CMS for color management.

BitPath Sans SC is a subset of Noto Sans CJK SC Regular distributed under the [SIL Open Font License](assets/OFL-NotoSansCJK.txt). The KFB header and tile layouts come from Bitroc AI’s `bitpath` repository (`src-tauri/src/kfb.rs` at `b8232f0`).
