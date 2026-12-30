//! Preview a non-interlaced PNG in a single pass. Only RGB(A)8 may keep its
//! rows for later inspection. Other PNGs need a separate, sample-preserving read.
use super::bands;
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbImage, RgbaImage};
use png::{BitDepth, ColorType};
use std::{
    fs::File,
    io::BufReader,
    path::Path,
    time::{Duration, Instant},
};

const BATCH_ROWS: u32 = 128;

// Round shared box edges once so odd dimensions don't lose the last column or row.
fn edge(i: u32, src: u32, dst: u32) -> usize {
    ((u64::from(i) * u64::from(src) + u64::from(dst / 2)) / u64::from(dst)) as usize
}

fn accumulate<const N: usize>(row: &[u8], edges: &[usize], sums: &mut [[u64; 4]]) {
    let pixels = row.as_chunks::<N>().0;
    for (sum, x) in sums.iter_mut().zip(edges.windows(2)) {
        for p in &pixels[x[0]..x[1]] {
            // Weight colors by alpha to avoid fringes from invisible RGB values.
            let a = if N == 2 || N == 4 {
                u64::from(p[N - 1])
            } else {
                1
            };
            for c in 0..3 {
                sum[c] += u64::from(p[if N <= 2 { 0 } else { c }]) * a;
            }
            sum[3] += a;
        }
    }
}

type RowConsumer<'a> = dyn FnMut(u32, &[u8], ColorType) -> Result<()> + 'a;

pub(super) enum Storage<'a> {
    OneRow,
    KeepIfPossible,
    Full,
    // A temporary-file failure must not prevent the overview from completing.
    Bands(&'a mut Result<bands::Writer>),
}

// The full-resolution path shares validation and cancellation with preview
// generation, but skips both the downsampling and the preview allocations.
fn read_rows(
    path: &Path,
    size: (u32, u32),
    mut storage: Storage<'_>,
    cancelled: &dyn Fn() -> bool,
    consume: &mut RowConsumer<'_>,
) -> Result<Option<DynamicImage>> {
    let (w, h) = size;
    ensure!(!cancelled(), "PNG loading cancelled");
    let mut decoder = png::Decoder::new(BufReader::with_capacity(65536, File::open(path)?));
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    // Let png expand packed samples, palette entries and tRNS color keys.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    ensure!(
        (info.width, info.height) == size
            && !info.interlaced
            && info.animation_control.is_none()
            && info.frame_control.is_none(),
        "PNG format or dimensions changed during loading"
    );
    if info.color_type == ColorType::Indexed {
        let palette = info.palette.as_deref().context("Missing PNG palette")?;
        ensure!(
            !palette.is_empty()
                && palette.len().is_multiple_of(3)
                && palette.len() <= 3 * (1 << info.bit_depth as u8),
            "Invalid PNG palette"
        );
    }
    let can_retain = matches!(info.color_type, ColorType::Rgb | ColorType::Rgba)
        && info.bit_depth == BitDepth::Eight;
    let (color, depth) = reader.output_color_type();
    let stride = reader.output_line_size(w).context("PNG row overflow")?;
    let samples = w as usize * color.samples();
    ensure!(
        matches!(depth, BitDepth::Eight | BitDepth::Sixteen)
            && color != ColorType::Indexed
            && stride <= 16 << 20
            && stride == samples * (depth as usize / 8),
        "Invalid PNG row size"
    );
    let mut data = Vec::new();
    let mut reserve_image = || -> Result<()> {
        let bytes = reader.output_buffer_size().context("PNG buffer overflow")?;
        ensure!(
            bytes as u64 <= super::load::MAX_BYTES,
            "PNG buffer too large"
        );
        data.try_reserve_exact(bytes)?;
        Ok(())
    };
    let retain = match storage {
        Storage::OneRow => false,
        Storage::Bands(_) => {
            ensure!(can_retain, "PNG pixel format changed during loading");
            false
        }
        Storage::KeepIfPossible => can_retain && reserve_image().is_ok(),
        Storage::Full => {
            ensure!(can_retain, "PNG requires original samples");
            reserve_image()?;
            true
        }
    };
    if !retain {
        data.try_reserve_exact(stride)?;
    }
    for row in 0..h {
        ensure!(!cancelled(), "PNG loading cancelled");
        let offset = if retain { row as usize * stride } else { 0 };
        data.resize(offset + stride, 0);
        let line = &mut data[offset..];
        ensure!(reader.read_row(line)?.is_some(), "Truncated PNG");
        if row + 1 == h {
            reader.finish()?;
        }
        if let Storage::Bands(cache) = &mut storage
            && let Ok(writer) = cache
            && let Err(error) = writer.write_row(line)
        {
            **cache = Err(error);
        }
        if depth == BitDepth::Sixteen {
            // Match image's rounded 16→8 conversion. Only the preview is
            // reduced, and the decoder has already handled 16-bit tRNS.
            for i in 0..samples {
                let value = u16::from_be_bytes([line[2 * i], line[2 * i + 1]]);
                line[i] = ((u32::from(value) + 128) / 257) as u8;
            }
        }
        consume(row, &line[..samples], color)?;
    }
    Ok(if !retain {
        None
    } else if color == ColorType::Rgba {
        Some(DynamicImage::ImageRgba8(
            RgbaImage::from_raw(w, h, data).context("Invalid RGBA buffer")?,
        ))
    } else {
        Some(DynamicImage::ImageRgb8(
            RgbImage::from_raw(w, h, data).context("Invalid RGB buffer")?,
        ))
    })
}

pub(super) fn full(
    path: &Path,
    size: (u32, u32),
    cancelled: &dyn Fn() -> bool,
) -> Result<DynamicImage> {
    read_rows(path, size, Storage::Full, cancelled, &mut |_, _, _| Ok(()))?
        .context("Missing PNG pixels")
}

pub(super) fn full_bands(
    path: &Path,
    size: (u32, u32),
    cancelled: &dyn Fn() -> bool,
) -> Result<bands::Bands> {
    let mut writer = Ok(bands::Writer::new(size)?);
    read_rows(
        path,
        size,
        Storage::Bands(&mut writer),
        cancelled,
        &mut |_, _, _| Ok(()),
    )?;
    writer?.finish()
}

pub(super) fn decode(
    path: &Path,
    size: (u32, u32),
    target: (u32, u32),
    storage: Storage<'_>,
    cancelled: &dyn Fn() -> bool,
    emit: &mut dyn FnMut(u32, RgbaImage),
) -> Result<Option<DynamicImage>> {
    let (w, h) = size;
    let (tw, th) = target;
    ensure!(
        (1..=w.min(8192)).contains(&tw) && (1..=h.min(8192)).contains(&th),
        "Invalid PNG preview dimensions"
    );
    let edges: Vec<_> = (0..=tw).map(|x| edge(x, w, tw)).collect();
    let mut sums = vec![[0; 4]; tw as usize];
    let mut band = Vec::new();
    let mut start = 0;
    let mut last = Instant::now();
    let mut y = 0;
    let mut top = 0;
    let mut bottom = edge(1, h, th);
    read_rows(path, size, storage, cancelled, &mut |row, line, color| {
        match color {
            ColorType::Grayscale => accumulate::<1>(line, &edges, &mut sums),
            ColorType::GrayscaleAlpha => accumulate::<2>(line, &edges, &mut sums),
            ColorType::Rgb => accumulate::<3>(line, &edges, &mut sums),
            ColorType::Rgba => accumulate::<4>(line, &edges, &mut sums),
            ColorType::Indexed => anyhow::bail!("Unexpanded PNG palette"),
        }
        if row as usize + 1 < bottom {
            return Ok(());
        }
        if band.is_empty() {
            band.try_reserve_exact((tw * (th - y).min(BATCH_ROWS) * 4) as usize)?;
        }
        for (sum, x) in sums.iter().zip(edges.windows(2)) {
            let count = ((x[1] - x[0]) * (bottom - top)) as u64;
            let weight = sum[3].max(1);
            let a = if matches!(color, ColorType::GrayscaleAlpha | ColorType::Rgba) {
                ((sum[3] + count / 2) / count) as u8
            } else {
                255
            };
            let color = |c: usize| ((sum[c] + weight / 2) / weight) as u8;
            band.extend_from_slice(&[color(0), color(1), color(2), a]);
        }
        let rows = y + 1 - start;
        if rows == BATCH_ROWS || y + 1 == th || last.elapsed() >= Duration::from_millis(32) {
            ensure!(!cancelled(), "PNG loading cancelled");
            let image = RgbaImage::from_raw(tw, rows, std::mem::take(&mut band))
                .context("Invalid PNG preview buffer")?;
            emit(start, image);
            start += rows;
            last = Instant::now();
        }
        sums.fill([0; 4]);
        top = bottom;
        y += 1;
        bottom = edge(y + 1, h, th);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use tempfile::NamedTempFile;

    fn fixture(
        w: u32,
        h: u32,
        color: ColorType,
        data: &[u8],
        trns: Option<&[u8]>,
    ) -> NamedTempFile {
        let file = NamedTempFile::new().unwrap();
        let mut encoder = png::Encoder::new(&file, w, h);
        encoder.set_color(color);
        if let Some(key) = trns {
            encoder.set_trns(key);
        }
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        file
    }

    #[test]
    fn uneven_boxes_cover_the_source_and_keep_exact_rgb() -> Result<()> {
        let data: Vec<_> = (0..3)
            .flat_map(|y| (0..5).flat_map(move |x| [x * 20, y * 40, 100]))
            .collect();
        let file = fixture(5, 3, ColorType::Rgb, &data, None);
        assert_eq!(full(file.path(), (5, 3), &|| false)?.as_bytes(), data);
        for retain in [false, true] {
            let mut pixels = Vec::new();
            let original = decode(
                file.path(),
                (5, 3),
                (2, 2),
                if retain {
                    Storage::KeepIfPossible
                } else {
                    Storage::OneRow
                },
                &|| false,
                &mut |y, band| {
                    assert_eq!(y as usize * 8, pixels.len());
                    pixels.extend(band.into_raw());
                },
            )?;
            assert_eq!(
                pixels,
                [
                    20, 20, 100, 255, 70, 20, 100, 255, 20, 80, 100, 255, 70, 80, 100, 255
                ]
            );
            assert_eq!(
                original.as_ref().map(|i| i.as_rgb8().unwrap().as_raw()),
                retain.then_some(&data)
            );
        }
        Ok(())
    }

    #[test]
    fn transparency_is_respected_in_both_preview_and_detail() -> Result<()> {
        let original = [200, 0, 0, 0, 0, 50, 100, 255];
        for file in [
            fixture(2, 1, ColorType::Rgba, &original, None),
            fixture(
                2,
                1,
                ColorType::Rgb,
                &[200, 0, 0, 0, 50, 100],
                Some(&[0, 200, 0, 0, 0, 0]),
            ),
        ] {
            let mut pixel = None;
            let img = decode(
                file.path(),
                (2, 1),
                (1, 1),
                Storage::KeepIfPossible,
                &|| false,
                &mut |_, band| pixel = Some(band[(0, 0)].0),
            )?
            .unwrap();
            assert_eq!(pixel, Some([0, 50, 100, 128]));
            assert_eq!(img.as_bytes(), original);
            assert_eq!(full(file.path(), (2, 1), &|| false)?.as_bytes(), original);
            let mut writer = bands::Writer::new((2, 1));
            let image = decode(
                file.path(),
                (2, 1),
                (1, 1),
                Storage::Bands(&mut writer),
                &|| false,
                &mut |_, band| assert_eq!(band[(0, 0)].0, [0, 50, 100, 128]),
            )?;
            assert!(image.is_none());
            assert_eq!(
                writer?
                    .finish()?
                    .read_rect(0, 0, 2, 1, &|| false)?
                    .as_bytes(),
                original
            );
        }
        Ok(())
    }

    #[test]
    fn failed_band_write_keeps_streaming_the_overview() -> Result<()> {
        let file = fixture(2, 400, ColorType::Rgb, &[9; 2400], None);
        // Simulate a failed append after the first row.
        let mut cache = bands::Writer::new((2, 1));
        let mut rows = 0;
        let original = decode(
            file.path(),
            (2, 400),
            (1, 200),
            Storage::Bands(&mut cache),
            &|| false,
            &mut |y, band| {
                assert_eq!(y, rows);
                rows += band.height();
                assert_eq!(band[(0, 0)].0, [9, 9, 9, 255]);
            },
        )?;
        assert_eq!(rows, 200);
        assert!(original.is_none() && cache.is_err());
        Ok(())
    }

    #[test]
    fn packed_gray_palette_and_sixteen_bit_samples_are_preview_only() -> Result<()> {
        use BitDepth::{Eight, One, Sixteen, Two};
        use ColorType::{Grayscale, GrayscaleAlpha, Indexed, Rgb, Rgba};
        let check = |color, depth, data: &[u8], key: Option<&[u8]>, expected| -> Result<()> {
            let file = NamedTempFile::new()?;
            let mut encoder = png::Encoder::new(&file, 2, 1);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if color == Indexed {
                encoder.set_palette([1, 2, 3, 4, 5, 6, 7, 8, 9].as_slice());
            }
            if let Some(key) = key {
                encoder.set_trns(key);
            }
            let mut writer = encoder.write_header()?;
            writer.write_image_data(data)?;
            writer.finish()?;
            let mut pixel = None;
            let original = decode(
                file.path(),
                (2, 1),
                (1, 1),
                Storage::OneRow,
                &|| false,
                &mut |_, band| pixel = Some(band[(0, 0)].0),
            )?;
            assert_eq!(pixel, Some(expected), "{color:?} {depth:?}");
            assert!(original.is_none());
            assert!(full(file.path(), (2, 1), &|| false).is_err());
            Ok(())
        };
        // Both packed examples include unused trailing bits in the last byte.
        check(Grayscale, One, &[0b0100_0000], None, [128, 128, 128, 255])?;
        check(Indexed, Two, &[0b0010_0000], Some(&[0]), [7, 8, 9, 128])?;
        check(
            GrayscaleAlpha,
            Eight,
            &[100, 0, 50, 255],
            None,
            [50, 50, 50, 128],
        )?;
        check(
            Grayscale,
            Sixteen,
            &[0, 0, 0, 255],
            Some(&[0, 0]),
            [1, 1, 1, 128],
        )?;
        check(
            GrayscaleAlpha,
            Sixteen,
            &[0, 0, 0, 0, 255, 255, 128, 128],
            None,
            [255, 255, 255, 64],
        )?;
        check(
            Rgb,
            Sixteen,
            &[0, 0, 0, 0, 0, 0, 255, 255, 128, 128, 0, 0],
            None,
            [128, 64, 0, 255],
        )?;
        check(
            Rgba,
            Sixteen,
            &[255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255],
            None,
            [0, 0, 255, 128],
        )
    }

    #[test]
    fn cancellation_stops_after_a_partial_band() {
        let file = fixture(1, 400, ColorType::Rgb, &[7; 1200], None);
        let stop = Cell::new(false);
        let result = decode(
            file.path(),
            (1, 400),
            (1, 200),
            Storage::OneRow,
            &|| stop.get(),
            &mut |y, band| {
                assert_eq!(y, 0);
                assert!(band.height() < 200);
                stop.set(true);
            },
        );
        assert!(stop.get() && result.is_err());
        let polls = Cell::new(0);
        let result = full(file.path(), (1, 400), &|| {
            polls.set(polls.get() + 1);
            polls.get() == 50
        });
        assert!(result.is_err());
        assert_eq!(polls.get(), 50);
    }

    #[test]
    fn never_completes_a_changed_or_truncated_image() -> Result<()> {
        let file = fixture(1, 400, ColorType::Rgb, &[7; 1200], None);
        let mut rows = 0;
        let mut read = |size| {
            decode(
                file.path(),
                size,
                (1, 200),
                Storage::OneRow,
                &|| false,
                &mut |y, band| {
                    assert_eq!(y, rows);
                    rows += band.height();
                },
            )
        };
        assert!(read((2, 400)).is_err());
        file.as_file()
            .set_len(file.as_file().metadata()?.len() - 12)?;
        assert!(read((1, 400)).is_err());
        assert!(rows < 200);
        Ok(())
    }
}
