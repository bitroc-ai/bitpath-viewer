#!/usr/bin/env python3
"""Build disposable fixtures with known pixels, geometry, and transfer syntax."""
import argparse
import io
from pathlib import Path
import struct

import numpy as np
from PIL import Image
from pydicom.dataset import Dataset, FileDataset, FileMetaDataset
from pydicom.encaps import encapsulate
from pydicom.tag import Tag
from pydicom.uid import (
    ComputedRadiographyImageStorage, CTImageStorage, EnhancedMRImageStorage,
    ExplicitVRLittleEndian, ImplicitVRLittleEndian, JPEGBaseline8Bit,
    JPEG2000, SecondaryCaptureImageStorage, generate_uid,
)
import tifffile


def dicom(sop, modality, study=None, series=None):
    meta = FileMetaDataset()
    meta.TransferSyntaxUID = ExplicitVRLittleEndian
    meta.MediaStorageSOPClassUID = sop
    meta.MediaStorageSOPInstanceUID = generate_uid()
    d = FileDataset(None, {}, file_meta=meta, preamble=b"\0" * 128)
    d.SOPClassUID = sop
    d.SOPInstanceUID = meta.MediaStorageSOPInstanceUID
    d.StudyInstanceUID = study or generate_uid()
    d.SeriesInstanceUID = series or generate_uid()
    d.Modality = modality
    d.StudyDescription = "Geometry smoke test"
    d.SeriesDescription = modality
    d.SamplesPerPixel = 1
    d.PhotometricInterpretation = "MONOCHROME2"
    d.PixelSpacing = [0.8, 0.7]
    return d


def add_pixels(d, samples, stored=12):
    d.Rows, d.Columns = samples.shape[-2:]
    d.BitsAllocated = samples.dtype.itemsize * 8
    d.BitsStored = stored
    d.HighBit = stored - 1
    d.PixelRepresentation = int(samples.dtype.kind == "i")
    d.PixelData = samples.tobytes()


def save(d, path):
    d.save_as(path, enforce_file_format=True)


def write_ct(out):
    # The normal has negative Z, so sorting Z alone gives the wrong order.
    direction = [0.0, 1.0, 0.0, 0.6, 0.0, 0.8]
    normal = (0.8, 0.0, -0.6)
    study, series = generate_uid(), generate_uid()
    out.mkdir(exist_ok=True)
    for i, filename in enumerate(["z-last", "a-first.IMA", "b-middle.dicom"]):
        d = dicom(CTImageStorage, "CT", study, series)
        d.ImageType = ["ORIGINAL", "PRIMARY", "AXIAL"]
        d.InstanceNumber = 9 - i
        d.ImageOrientationPatient = direction
        d.ImagePositionPatient = [i * 5 * v for v in normal]
        d.RescaleSlope = 2
        d.RescaleIntercept = -1024
        d.WindowCenter = 40
        d.WindowWidth = 400
        pixel = np.arange(128 * 128).reshape(128, 128) % 768 - 384 + i * 100
        add_pixels(d, pixel.astype("<i2"))
        if i == 1:
            d.file_meta.TransferSyntaxUID = ImplicitVRLittleEndian
        if i == 0:
            # A TIFF-looking preamble is legal in a Part 10 DICOM file.
            d.preamble = b"II*\0" + b"\0" * 124
        save(d, out / filename)
    (out / "notes.txt").write_text("This file should be ignored.\n")


def write_mixed_series(out):
    out.mkdir(exist_ok=True)
    study, series = generate_uid(), generate_uid()
    for i in (1, 2):
        d = dicom(CTImageStorage, "CT", study, series)
        d.InstanceNumber = 10 - i
        d.ImageType = ["DERIVED", "SECONDARY", "MPR"]
        d.ImageOrientationPatient = [1, 0, 0, 0, 1, 0]
        d.ImagePositionPatient = [0, 0, i]
        add_pixels(d, np.full((2, 3), i, dtype="<i2"))
        save(d, out / f"ct-{i}")
    for planar in (0, 1):
        d = dicom(SecondaryCaptureImageStorage, "CT", study, series)
        d.InstanceNumber = planar + 1
        d.PhotometricInterpretation = "RGB"
        d.SamplesPerPixel = 3
        d.PlanarConfiguration = planar
        d.Rows, d.Columns = 1, 3
        d.BitsAllocated = d.BitsStored = 8
        d.HighBit = 7
        d.PixelRepresentation = 0
        pixels = np.array([[11, 24, 39], [72, 80, 99], [110, 120, 130]], dtype=np.uint8)
        d.PixelData = (pixels.T if planar else pixels).tobytes()
        save(d, out / f"capture-{planar}")
    d.PhotometricInterpretation = "YBR_FULL"
    save(d, out.parent / "unsupported-color.dcm")


def write_dx(out):
    d = dicom(ComputedRadiographyImageStorage, "CR")
    d.PhotometricInterpretation = "MONOCHROME1"
    d.PresentationLUTShape = "INVERSE"
    d.WindowCenter = [128, 90]
    d.WindowWidth = [256, 128]
    pixels = np.tile(np.arange(256, dtype=np.uint8), (192, 1))
    add_pixels(d, pixels, 8)
    save(d, out / "cr-mono1.dcm")
    d.SOPInstanceUID = generate_uid()
    d.file_meta.MediaStorageSOPInstanceUID = d.SOPInstanceUID
    d.file_meta.TransferSyntaxUID = JPEGBaseline8Bit
    stream = io.BytesIO()
    Image.fromarray(pixels).save(stream, format="JPEG", quality=95)
    d.PixelData = encapsulate([stream.getvalue()])
    d["PixelData"].is_undefined_length = True
    save(d, out / "cr-jpeg-baseline.dcm")
    # The regular explicit-VR header remains readable under an unknown UID.
    data = (out / "cr-mono1.dcm").read_bytes()
    data = data.replace(str(ExplicitVRLittleEndian).encode(), b"1.2.840.10008.9.9.9", 1)
    (out / "cr-unknown.ima").write_bytes(data)


def write_zero_vr(out):
    d = dicom(ComputedRadiographyImageStorage, "DX")
    d.InstitutionName = "Test Hospital"
    d.InstitutionAddress = "Test Address"
    item = Dataset()
    item.ReferencedSOPInstanceUID = generate_uid()
    item.is_undefined_length_sequence_item = True
    d.ReferencedStudySequence = [item]
    d["ReferencedStudySequence"].is_undefined_length = True
    d.add_new(Tag(0x0509, 0x8001), "LO", "private test")
    add_pixels(d, np.arange(1024, dtype="<u2").reshape(32, 32))

    stream = io.BytesIO()
    save(d, stream)
    data = bytearray(stream.getvalue())
    changed = []
    for tag, vr, value in (
        (Tag(0x0008, 0x0080), b"LO", b"Test Hospital "),
        (Tag(0x0008, 0x0081), b"ST", b"Test Address"),
        (Tag(0x0509, 0x8001), b"LO", b"private test"),
    ):
        signature = struct.pack("<HH2sH", tag.group, tag.element, vr, len(value)) + value
        at = data.index(signature)
        data[at+4:at+6] = b"\0\0"
        changed.append(at)
    # Include a retired group length as found in the original export.
    private = changed[-1]
    data[private:private] = struct.pack("<HH2sHI", 0x0509, 0, b"UL", 4, 20)
    (out / "dx-zero-vr").write_bytes(data)
    (out / "dx-zero-vr-truncated.dcm").write_bytes(data[:-2])


def write_mr(out):
    d = dicom(EnhancedMRImageStorage, "MR")
    d.NumberOfFrames = 8
    org = Dataset()
    org.DimensionOrganizationUID = generate_uid()
    d.DimensionOrganizationSequence = [org]
    d.DimensionIndexSequence = []
    for tag in (Tag(0x0020, 0x9057), Tag(0x0020, 0x9128)):
        index = Dataset()
        index.DimensionOrganizationUID = org.DimensionOrganizationUID
        index.DimensionIndexPointer = tag
        index.FunctionalGroupPointer = Tag(0x0020, 0x9111)
        d.DimensionIndexSequence.append(index)
    orientation = Dataset()
    orientation.ImageOrientationPatient = [1, 0, 0, 0, 1, 0]
    shared = Dataset()
    shared.PlaneOrientationSequence = [orientation]
    d.SharedFunctionalGroupsSequence = [shared]
    d.PerFrameFunctionalGroupsSequence = []
    images = []
    for phase, slice_index in [(2, 4), (1, 3), (2, 2), (1, 1), (1, 4), (2, 1), (1, 2), (2, 3)]:
        content = Dataset()
        content.DimensionIndexValues = [slice_index, phase]
        content.TemporalPositionIndex = phase
        content.InStackPositionNumber = slice_index
        position = Dataset()
        position.ImagePositionPatient = [0, 0, 3 * slice_index]
        transform = Dataset()
        transform.RescaleSlope = phase
        transform.RescaleIntercept = 7
        transform.RescaleType = "US"
        group = Dataset()
        group.FrameContentSequence = [content]
        group.PlanePositionSequence = [position]
        group.PixelValueTransformationSequence = [transform]
        d.PerFrameFunctionalGroupsSequence.append(group)
        images.append(np.full((64, 64), phase * 100 + slice_index, dtype="<u2"))
    add_pixels(d, np.stack(images))
    save(d, out / "mr-enhanced.dcm")


def write_tiff(out):
    y, x = np.indices((753, 1025), dtype=np.uint16)
    rgb = np.stack([x % 256, y % 256, (x // 5 + y // 5) % 256], axis=-1).astype(np.uint8)
    tifffile.imwrite(out / "single-strip.tif", rgb, photometric="rgb", rowsperstrip=61, compression="deflate")
    with tifffile.TiffWriter(out / "pyramid-bigtiff.tiff", bigtiff=True) as t:
        t.write(rgb, photometric="rgb", subifds=2, rowsperstrip=64)
        t.write(rgb[::2, ::2], photometric="rgb", subfiletype=1, tile=(64, 64))
        t.write(rgb[::4, ::4], photometric="rgb", subfiletype=1, tile=(64, 64))
    planar = np.moveaxis(rgb, -1, 0)
    tifffile.imwrite(out / "planar.tiff", planar, photometric="rgb", planarconfig="separate", rowsperstrip=31)


def write_kfb(out, extension, codec, compression):
    height, width, edge = 540, 580, 256
    records = []
    payload = bytearray()
    index_at = 92
    for level in range(2):
        w, h = width >> level, height >> level
        for y in range(0, h, edge):
            for x in range(0, w, edge):
                tile_w, tile_h = min(edge, w - x), min(edge, h - y)
                yy, xx = np.indices((tile_h, tile_w))
                pixels = np.stack(((xx + x) % 256, (yy + y) % 256, (xx + yy + 40) % 256), axis=-1)
                buffer = io.BytesIO()
                Image.fromarray(pixels.astype(np.uint8)).save(buffer, format=codec)
                block = buffer.getvalue()
                identifier = len(records) if level == 0 else -8388608 - len(records)
                records.append((x, y, tile_w, tile_h, identifier, len(block), len(payload)))
                payload.extend(block)
    header = bytearray(92)
    header[4:7] = b"KFB"
    struct.pack_into("<4I4s", header, 16, len(records), height, width, 40, compression)
    struct.pack_into("<Qf", header, 68, index_at, 0.25)
    struct.pack_into("<I", header, 88, edge)
    table = bytearray(64 * len(records))
    for i, (x, y, w, h, identifier, length, offset) in enumerate(records):
        struct.pack_into("<4Ii", table, 64 * i + 4, x, y, w, h, identifier)
        struct.pack_into("<Iq", table, 64 * i + 32, length, len(table) + offset)
    (out / ("tiles." + extension)).write_bytes(header + table + payload)


def write_rasters(out):
    exif = Image.Exif()
    exif[274] = 6
    Image.new("RGB", (3, 2), "white").save(out / "rotated.jpeg", exif=exif)
    # Just over 2**24 pixels. Only the original contains the exact center marker.
    with Image.new("RGB", (4200, 4000), (46, 93, 170)) as large:
        large.paste("white", (1400, 1000, 2800, 3000))
        large.save(out / "large-rotated.jpg", exif=exif)
        large.putpixel((2100, 2000), (34, 56, 78))
        large.save(out / "large.webp", lossless=True, method=0)
        large.save(out / "large.png", compress_level=1)
    with Image.new("I;16", (4200, 4000)) as mask:
        mask.putpixel((2100, 2000), 32769)
        mask.save(out / "large-mask.png", compress_level=1)
    rgba = Image.new("RGBA", (3, 1), (1, 2, 3, 128))
    rgba.save(out / "rgba.webp", lossless=True)
    rgba.save(out / "rgba.png")
    for value in (1, 255, 256, 65535, 258):
        dtype = np.uint8 if value <= 255 else np.uint16
        Image.fromarray(np.array([[0, value, 0]], dtype=dtype)).save(out / f"id-{value}.png")
    packed = Image.new("1", (11, 3))
    packed.putpixel((5, 1), 1)
    packed.save(out / "packed.png")
    indexed = Image.new("P", (3, 1))
    indexed.putpalette([17, 17, 17] * 4)
    indexed.putdata([0, 3, 2])
    indexed.save(out / "indexed.png", bits=2)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--lossy-jpeg2000", action="store_true", help="requires pylibjpeg-openjpeg")
    args = parser.parse_args()
    out = args.directory
    out.mkdir(parents=True, exist_ok=True)
    write_ct(out / "ct-series")
    write_mixed_series(out / "mixed-series")
    write_rasters(out)
    write_dx(out)
    write_zero_vr(out)
    write_mr(out)
    write_tiff(out)
    write_kfb(out, "kfb", "JPEG", b"JPEG")
    write_kfb(out, "sxs", "JPEG2000", b"JP2K")
    if args.lossy_jpeg2000:
        d = dicom(CTImageStorage, "CT")
        add_pixels(d, np.arange(128**2, dtype="<i2").reshape(128, 128) % 4096 - 2048)
        d.compress(JPEG2000, j2k_cr=[4])
        save(d, out / "ct-jpeg2000-lossy.dcm")


if __name__ == "__main__":
    main()
