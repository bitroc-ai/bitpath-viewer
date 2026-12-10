# Format coverage and known issues

The baseline checks below ran on Apple Silicon with macOS 26.5 using the 0.1.0 package. The DX compatibility check used 0.1.1. The [current smoke suite](../scripts/smoke.py) also checks JPEG orientation, WebP alpha, and PNG mask values against generated fixtures.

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
