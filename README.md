# BitPath Viewer

**English** · [简体中文](README.zh-CN.md)

BitPath Viewer is a read-only desktop app for whole-slide images (WSI), grayscale DICOM studies, and ordinary image files. It decodes and renders local files on macOS and Windows. The packaged app runs offline.

![BitPath Viewer in English and light mode, showing an Aperio slide with a 250 μm reference grid, the Navigator, and the Info panel](assets/viewer-en.webp)

## Open an image

Open a file or a DICOM study folder from the **Open** menu, or drop it onto the canvas. The menu also lists recently opened items. Use the controls at the upper right to toggle the **Info panel** (**I**), change the interface language, or switch between light and dark mode.

| Input | What to expect |
| --- | --- |
| Whole-slide image | Open the slide file. For MRXS, VMS, and VMU, keep the companion files in their original relative locations. Scroll to zoom and drag to pan. Click a region in the collapsible **Navigator** to center it, or drag the viewport rectangle to pan. The viewer loads visible tiles on demand. |
| Grayscale DICOM | Open one file or a folder to scan it recursively. Select a series, phase, or echo in the Info panel. By default, scroll through slices and Shift-scroll to zoom. The status bar lets you swap those actions. Right-drag to adjust window and level. The acquisition plane opens by default. |
| JPEG, PNG, or static WebP | Hover to inspect pixel coordinates and values. For PNG masks, select binary, class, or instance mode. Grayscale and indexed masks preserve the original sample IDs. In Aura RGB instance mode, the ID is `R * 256 + G` and the class is `B`. |

Mixed DICOM series open on their slices. Select **Reference images** in the sidebar to view, pan, and zoom unsigned 8-bit RGB captures. Reference images are excluded from reconstruction and comparison.

For slides, raster images, and original DICOM frames, use **Fit** in the floating zoom bar, double-click the canvas, or press **F** to fit the image. Select **1:1** in the zoom bar to show the image at native pixel size. Individual DICOM frames are limited to 16,777,216 pixels. DICOM objects are limited to 384 MiB.

**Large images** open with a preview above 16,777,216 pixels. Zoom in, pause the pointer over a pixel, or select a mask mode to load the original as needed. JPEG, PNG and WebP originals can use up to 67,108,864 pixels and 256 MiB of decoded samples in memory.

Larger non-interlaced 8-bit RGB or RGBA PNGs support full detail and pixel inspection up to 268,435,456 pixels using a temporary file. This file uses up to 1 GiB and is released when you switch or close images. Mask modes require an in-memory original. **Preview only** in the status bar means 1:1, exact pixel values and masks are unavailable. See [format-specific limits and coverage](docs/compatibility.md#large-images).

### CT and MR review

![BitPath Viewer in English showing an original axial chest CT slice at top left, three linked MPR planes at top right, lung and soft-tissue windows at bottom left, and a 3D volume rendering of the chest at bottom right.](assets/ct-views-en.webp)

All four views use chest CT case LIDC-IDRI-0001. Compare shows slice 83 of 133 in the lung window on the left and the soft-tissue window on the right. [Download this DICOM series](https://services.cancerimagingarchive.net/nbia-api/services/v1/getImage?SeriesInstanceUID=1.3.6.1.4.1.14519.5.2.1.6279.6001.179049373636438705059720603192)

CT data by S. G. Armato III et al. (2015), *Data From LIDC-IDRI*, The Cancer Imaging Archive. [Dataset DOI](https://doi.org/10.7937/K9/TCIA.2015.LO9QL9SX) · [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/)

In Original, MPR, and Compare, the status bar provides single-step and Cine playback for a browsable stack. In MPR and Compare it follows the active pane. Playback defaults to 12 fps and can run forward or backward at 1–60 fps, with optional looping. For identified temporal phases in **Original** view, enable playback at a fixed anatomical position.

Switch between **Original**, **MPR**, **Compare**, and **3D** in the toolbar (or press **1**–**4**, **Esc** for Original). Click or drag in MPR to locate the same patient point in three planes. Adjust oblique angles in the Info panel or select a slab thickness for MIP, MinIP, or average projection. With the default wheel setting, scroll to move through a plane and Shift-scroll to zoom. Middle-drag to pan or right-drag to adjust the window.

In studies with at least two images, **Compare** lets you switch between two, three, or four panes and pick each pane’s series from its corner badge or the Info panel. Position linking selects the closest acquired slice in patient space after checking the frame of reference, orientation, and coverage. When slice spacing differs, several thin slices can map to one thick slice. Zoom, pan, and window linking have separate controls. In **3D**, rotate or clip the surface or volume rendering, adjust threshold, opacity, and clip depth in the Info panel, then click visible material to locate it in MPR. MR thresholds use the selected acquisition’s signal scale.

Drag with **Length** (**D**) or **Ellipse ROI** (**E**) to measure distance, area, and mean intensity. For a temporal acquisition, a primary ROI can be sampled across phases using patient coordinates. The curve uses acquisition times when available and ordered, otherwise phase numbers. Patient motion can change which tissue lies inside the ROI. Switching back to **Original** opens the primary selection at the nearest acquired slice.

When entering MPR or 3D from Original, the viewer keeps the current stack if its geometry supports reconstruction. Otherwise it selects the eligible stack with the most frames in the same study. If none qualify, the MPR and 3D controls are disabled. If you select an irregular stack within reconstruction, the viewer shows native slices and the reason reconstruction is unavailable. Volume decoding is on demand, with a 768 MiB per-volume budget and the GPU’s 3D texture size limit.

### WSI reference grid

Open the main whole-slide image and click the grid icon in the floating zoom bar or press **G** to toggle the overlay. Click the spacing value next to the icon to choose a cell size. Selecting a spacing also turns the grid on.

| Slide pixel spacing | Available cell sizes |
| --- | --- |
| Calibrated | 100 μm, 250 μm, 500 μm (default), or 1 mm |
| Uncalibrated | 128 px, 256 px, 512 px (default), or 1024 px, measured in source pixels |

Hover over the slide to see the grid row and column, counted from 1 at the slide’s upper-left corner. The grid is anchored to the slide, so a tissue point keeps the same row and column as you pan or zoom. At low zoom, the overlay draws fewer lines and shows how many cells separate adjacent lines.

## Run from source

Install stable Rust, CMake, and a C++ toolchain (Xcode Command Line Tools on macOS, or Visual Studio C++ Build Tools and the Windows SDK on Windows). From the repository root, open the bundled PNG to check your setup:

```sh
cargo run --locked -- assets/bitpath.png
```

Run `cargo run --locked` to start with an empty window. To exercise the same readers without opening a window, run:

```sh
cargo run --locked -- --inspect assets/bitpath.png
```

For vendor slides, install OpenSlide 4. On macOS, run `brew install openslide`. On Windows, copy the OpenSlide x64 runtime DLLs, including `libopenslide-1.dll`, next to the debug executable in `target/debug/`. Release packages include the runtime.

## Find your way around the code

Start with [src/source.rs](src/source.rs). Both the desktop app and `--inspect` use it to open input. It routes directories to the DICOM catalog and probes files for slides, raster images, then DICOM.

| If you’re changing… | Start here |
| --- | --- |
| A slide reader, pyramid level, or tile | [src/wsi/](src/wsi/) — OpenSlide, TIFF/BigTIFF, and KFB/SXS readers |
| Study grouping, slice order, or pixel decoding | [src/dicom/](src/dicom/) — study catalog, frame geometry, and grayscale decoding |
| PNG masks, sample values, or image metadata | [src/raster.rs](src/raster.rs) and [src/raster/metadata.rs](src/raster/metadata.rs) |
| Large previews, detail tiles, or temporary storage | [load.rs](src/raster/load.rs), [canvas.rs](src/raster/canvas.rs), and [bands.rs](src/raster/bands.rs) |
| Interface controls and navigation | [src/app.rs](src/app.rs) for the egui interface, [src/theme.rs](src/theme.rs) for themes and controls, and [src/navigator.rs](src/navigator.rs) for the slide overview |
| MPR, linked comparison, 3D, or Cine | [src/workstation/](src/workstation/) |
| WSI grid or rendering | [src/grid.rs](src/grid.rs) for the reference grid and [src/render.rs](src/render.rs) for the camera and rendering |

## Test and package

```sh
cargo fmt --check
cargo test --locked
```

To build an installer, install Python 3 and run [scripts/package-macos.sh](scripts/package-macos.sh) with Bash, or [scripts/package-windows.ps1](scripts/package-windows.ps1) with PowerShell 7 and NSIS. Both scripts verify the OpenSlide download and write the installer to `dist/`.

Only pushing a new `v*` tag starts packaging and deployment. Pushes to `main` and pull requests do not trigger the workflow. Sync the package version in `Cargo.toml` and `Cargo.lock` before tagging. Use `vMAJOR.MINOR.PATCH` (e.g. `v0.3.0`) or omit a zero patch (`v1.0` for `1.0.0`). The [release workflow](.github/workflows/packages.yml) builds Apple Silicon and Intel DMGs and a Windows x64 installer, runs pixel and slice-order checks against the packaged executables, and deploys the installers to GitHub Pages. Set the repository’s Pages source to **GitHub Actions** and allow only `v*` tags in the deployment environment. To preview the download site locally, run `python3 web/build.py` and open `dist/site/index.html`.

## License

BitPath Viewer is licensed under the [MIT License](LICENSE). Bundled third-party components carry their own licenses.

### Third-party components

Packages bundle the [OpenSlide 4.0.1 runtime](https://github.com/openslide/openslide-bin/releases/tag/v4.0.1.2), its license notices, and corresponding source archives. Cargo pins the Rust dependencies in [Cargo.lock](Cargo.lock). Native components include libwebp for large static WebP files, CharLS for JPEG-LS, OpenJPEG for JPEG 2000, and Little CMS for color management.

BitPath Sans SC is a subset of Noto Sans CJK SC Regular distributed under the [SIL Open Font License](assets/OFL-NotoSansCJK.txt). The KFB header and tile layouts come from Bitroc AI’s `bitpath` repository (`src-tauri/src/kfb.rs` at `b8232f0`).
