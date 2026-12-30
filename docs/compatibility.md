# Format coverage and known issues

The baseline checks below ran on Apple Silicon with macOS 26.5 using the 0.1.0 package. The DX compatibility check used 0.1.1. The [current smoke suite](../scripts/smoke.py) also checks JPEG orientation, WebP alpha, and PNG mask values against generated fixtures.

## Large images

JPEG, PNG and WebP files up to 16,777,216 pixels open directly. Above that threshold the viewer prepares a preview in display orientation, then loads the original on demand. The in-memory original must fit both 67,108,864 pixels and 256 MiB of decoded samples. Codec workspace, mask IDs, preview buffers and textures use additional memory. JPEG and WebP files are also limited to 256 MiB on disk.

| Format | Beyond the in-memory budget |
| --- | --- |
| Sequential JPEG | Reduced preview when the decoder supports scaling and the color layout. Progressive JPEGs require the in-memory budget. |
| Non-interlaced RGB or RGBA PNG, 8 bits per channel | Full detail and exact pixel values via temporary storage. Mask modes require an in-memory original. |
| Other non-interlaced PNGs | Preview only. Grayscale and indexed masks within budget use the original sample IDs, including packed and 16-bit values. |
| Static lossy WebP without alpha | Scaled preview only. Lossless or transparent WebP requires the in-memory budget. |
| Interlaced PNG and animated WebP | Require the in-memory budget. WebP displays its first frame. APNG is unsupported. |

All paths enforce a maximum of 268,435,456 pixels and 1,048,576 pixels per side, subject to codec limits. The temporary PNG file holds 3 bytes per RGB pixel or 4 for RGBA and RGB with a transparency key. It uses up to 1 GiB and is released after the last read when switching images or closing the viewer. If storage fails, the preview remains available and the Info panel shows the cause.

The viewer keeps up to 96 detail tiles of 512 × 512 pixels, or 32 on lower-memory devices. The preview cache uses up to 32 MiB or 12 MiB respectively. **Preview only** disables 1:1 and mask controls. Pixel inspection always reads original data.

Run `bitpath-viewer --inspect-preview FILE` or `--inspect-preview-low FILE` to check the preview up to a long edge of 1,920 or 1,280 pixels. Small images use the direct path. The output reports whether an original was retained during preview generation. Use `--inspect FILE` to explicitly request full resolution and check the center pixel.

## Whole-slide images

| Format | Sample coverage |
| --- | --- |
| SVS, NDPI, MRXS | Aperio SVS, Hamamatsu CMU-1 NDPI, and MIRAX CMU-1 1/16 opened on macOS. The MRXS check included detail tiles, blank edges, associated images, and the error for missing companion files. |
| TIFF, BigTIFF | A public tiled pyramid and generated strip, planar, and BigTIFF SubIFD fixtures passed. |
| KFB, SXS | JPEG tiles from real KFB slides passed at multiple levels and edges. SXS coverage uses a generated KFB-layout file with JPEG 2000 tiles. Vendor SXS samples still need testing. |
| SCN, BIF | OpenSlide reported “Can't find main image” for the Leica fluorescence SCN and `Bad direction attribute "LEFT"` for Ventana-1 BIF. Brightfield SCN and other BIF scan directions remain unverified. |
| VMS, VMU | The viewer delegates these multifile formats to OpenSlide. Complete sample sets remain unverified. |

Public slide samples come from the [OpenSlide test data collection](https://openslide.cs.cmu.edu/download/openslide-testdata/).

## Grayscale DICOM

The reader handles 1-, 8-, and 16-bit allocated samples. When geometry is available, it sorts slices by position along the slice normal. The sidebar reports the fallback sort order when geometry is incomplete.

| Transfer syntax | UID | Sample |
| --- | --- | --- |
| Implicit VR Little Endian | `1.2.840.10008.1.2` | Generated oblique CT |
| Explicit VR Little Endian | `1.2.840.10008.1.2.1` | Public CT and MR, generated CR and enhanced MR |
| RLE Lossless | `1.2.840.10008.1.2.5` | MR |
| JPEG Baseline | `1.2.840.10008.1.2.4.50` | Generated MONOCHROME1 CR |
| JPEG Lossless, first-order prediction | `1.2.840.10008.1.2.4.70` | Public grayscale sample |
| JPEG-LS Lossless | `1.2.840.10008.1.2.4.80` | Public MR |
| JPEG 2000 Lossless | `1.2.840.10008.1.2.4.90` | Public MR |
| JPEG 2000 Lossy | `1.2.840.10008.1.2.4.91` | Generated CT |

The oblique CT fixture puts filenames, instance numbers, and Z coordinates in a different order from the actual slices. The enhanced MR fixture checks two phases at the same positions and per-frame rescaling. An unknown-syntax fixture checks that readable metadata stays available and pixel decoding reports the unsupported UID. Public DICOM samples come from [pydicom](https://github.com/pydicom/pydicom/tree/main/src/pydicom/data/test_files) and [pydicom-data](https://github.com/pydicom/pydicom-data).

A 2,318 × 3,056 DX image with 12 stored bits also passed. Its Explicit VR Little Endian header contained zeroed VR bytes in top-level short-form elements. The reader recovers those fields in memory and rejects truncated pixel data.

Mixed series keep reference images in a separate Original-view stack. The reader supports unsigned 8-bit RGB with interleaved or planar channels. Unsupported color formats remain selectable and report a per-image error. Reference images are excluded from reconstruction and comparison.

### Viewing and reconstruction

A stack can open in Original view even when its geometry is unsuitable for MPR or 3D. Reconstruction requires at least two slices with patient positions, consistent orientations and pixel spacing, and regularly spaced positions. A regular gantry tilt is supported. The decoded volume is limited to 768 MiB of voxel data and must fit the GPU’s 3D texture dimensions.

Compare is available when the study contains at least two images. Spatial linking additionally requires compatible patient reference frames and nearly parallel planes. Panes can still be browsed independently when the geometry is incompatible. A position outside the other stack’s coverage is marked as out of range.

## Package checks

The macOS baseline ran the executable from a mounted DMG with network and Homebrew library access blocked. A separate Metal window check confirmed CT slice changes and orientation labels. The cross-built Windows x64 installer passed integrity and contents checks. The baseline left Windows offline GUI testing, real enhanced multiframe studies, and cross-platform comparisons with reference viewers open.

To reproduce the generated-fixture checks, use a Python virtual environment and pass the path to the executable inside the installed package:

```sh
python -m pip install "pydicom>=3,<4" numpy pillow tifffile pylibjpeg pylibjpeg-openjpeg
python scripts/make-smoke-fixtures.py smoke-fixtures --lossy-jpeg2000
python scripts/smoke.py "/path/to/bitpath-viewer" smoke-fixtures
```

The smoke test verifies the SHA-256 digest of [CMU-1-Small-Region.svs](../scripts/fixtures/CMU-1-Small-Region.svs) and opens it with the bundled OpenSlide runtime. This [CC0 Aperio sample](https://openslide.cs.cmu.edu/download/openslide-testdata/Aperio/) is included in the repository so the test runs offline.
