//! A private, seekable copy of expanded RGB(A)8 rows for oversized PNGs.
use super::load::{MAX_PIXELS, MAX_SIDE};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbImage, RgbaImage};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    sync::Mutex,
};

const BUFFER: usize = 128 << 10;

pub(super) struct Writer {
    file: BufWriter<File>,
    size: (u32, u32),
    channels: usize,
    rows: u32,
}

impl Writer {
    pub(super) fn new(size: (u32, u32)) -> Result<Self> {
        let (w, h) = size;
        ensure!(
            w.min(h) > 0 && w.max(h) <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS,
            "Invalid PNG cache dimensions"
        );
        Ok(Self {
            file: BufWriter::with_capacity(BUFFER, tempfile::tempfile()?),
            size,
            channels: 0,
            rows: 0,
        })
    }

    pub(super) fn write_row(&mut self, row: &[u8]) -> Result<()> {
        let width = self.size.0 as usize;
        ensure!(self.rows < self.size.1, "Too many PNG rows");
        ensure!(
            row.len() == width * 3 || row.len() == width * 4,
            "Invalid PNG row size"
        );
        let channels = row.len() / width;
        ensure!(
            self.rows == 0 || self.channels == channels,
            "PNG row format changed"
        );
        self.file.write_all(row)?;
        self.channels = channels;
        self.rows += 1;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Bands> {
        ensure!(self.rows == self.size.1, "Incomplete PNG cache");
        // into_inner flushes buffered rows and propagates delayed write errors.
        let file = self.file.into_inner().map_err(|e| e.into_error())?;
        Ok(Bands {
            file: Mutex::new(file),
            size: self.size,
            channels: self.channels,
        })
    }
}

pub(super) struct Bands {
    file: Mutex<File>,
    size: (u32, u32),
    channels: usize,
}

impl Bands {
    pub(super) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(super) fn read_rect(
        &self,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<DynamicImage> {
        ensure!(
            w.min(h) > 0
                && w.max(h) <= 2048
                && w <= self.size.0.saturating_sub(x)
                && h <= self.size.1.saturating_sub(y),
            "Invalid PNG cache region"
        );
        ensure!(!cancelled(), "PNG loading cancelled");
        let stride = self.size.0 as usize * self.channels;
        let row = w as usize * self.channels;
        let offset = y as usize * stride + x as usize * self.channels;
        let bytes = row * h as usize;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes)?;
        data.resize(bytes, 0);

        // Buffer several scanlines for narrow pages. When most of a scanline
        // would be discarded, read just the requested segment and seek ahead.
        let capacity = if stride <= row * 8 { BUFFER } else { row };
        let mut file = self
            .file
            .lock()
            .map_err(|_| anyhow::anyhow!("PNG cache lock poisoned"))?;
        file.seek(SeekFrom::Start(offset as u64))?;
        let mut input = BufReader::with_capacity(capacity, &mut *file);
        for (i, line) in data.chunks_exact_mut(row).enumerate() {
            if i > 0 {
                ensure!(!cancelled(), "PNG loading cancelled");
                if stride != row {
                    input.seek_relative((stride - row) as i64)?;
                }
            }
            input.read_exact(line)?;
        }
        Ok(if self.channels == 4 {
            DynamicImage::ImageRgba8(
                RgbaImage::from_raw(w, h, data).context("Invalid RGBA buffer")?,
            )
        } else {
            DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, data).context("Invalid RGB buffer")?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rgb_and_transparent_rgba_at_page_edges() -> Result<()> {
        for channels in [3, 4] {
            let mut writer = Writer::new((1200, 64))?;
            let mut row = vec![0; 1200 * channels];
            for y in 0..64 {
                row[0] = y + 1;
                row[1199 * channels..][..3].copy_from_slice(&[9, 12, y]);
                writer.write_row(&row)?;
            }
            let bands = writer.finish()?;
            assert_eq!(bands.size(), (1200, 64));
            let tile = bands.read_rect(688, 1, 512, 63, &|| false)?;
            let edge = bands.read_rect(1199, 62, 1, 2, &|| false)?;
            assert_eq!(tile.as_bytes().len(), 512 * 63 * channels);
            assert_eq!(
                &tile.as_bytes()[(512 * 63 - 1) * channels..],
                &[9, 12, 63, 0][..channels]
            );
            assert_eq!(&edge.as_bytes()[..channels], &[9, 12, 62, 0][..channels]);
            assert_eq!(bands.read_rect(0, 0, 1200, 1, &|| false)?.as_bytes()[0], 1);
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_rows_regions_and_cancelled_reads() -> Result<()> {
        assert!(Writer::new((1, 0)).is_err());
        assert!(Writer::new((1, (1 << 20) + 1)).is_err());
        assert!(Writer::new((1 << 16, 4097)).is_err());
        assert!(Writer::new((2, 2))?.finish().is_err());
        let mut writer = Writer::new((1, 2))?;
        assert!(writer.write_row(&[0; 2]).is_err());
        writer.write_row(&[0; 3])?;
        assert!(writer.write_row(&[0; 4]).is_err());
        writer.write_row(&[0; 3])?;
        assert!(writer.write_row(&[0; 3]).is_err());
        let bands = writer.finish()?;
        assert!(bands.read_rect(u32::MAX, 0, 1, 1, &|| false).is_err());
        assert!(bands.read_rect(0, 1, 1, 2, &|| false).is_err());
        assert!(bands.read_rect(0, 0, 0, 1, &|| false).is_err());
        assert!(bands.read_rect(0, 0, 1, 2, &|| true).is_err());
        Ok(())
    }
}
