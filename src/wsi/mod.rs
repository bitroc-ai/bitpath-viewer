use crate::i18n::Text;
mod kfb;
mod slide;
mod tiff_file;

use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage};
use std::{collections::HashMap, fs::File, io::Read, path::Path};

pub const TILE: u32 = 256;
const MAX_IMAGE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    pub downsample: [f64; 2],
}

#[derive(Clone, Debug)]
pub struct Info {
    pub format: String,
    pub levels: Vec<Level>,
    pub mpp: Option<[f64; 2]>,
    pub associated: Vec<String>,
    pub has_icc: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub level: usize,
    pub x: u32,
    pub y: u32,
}

impl Tile {
    pub fn bounds(self, level: Level) -> [u32; 4] {
        let x = self.x * TILE;
        let y = self.y * TILE;
        [x, y, TILE.min(level.width - x), TILE.min(level.height - y)]
    }
}

pub struct Slide {
    pub info: Info,
    reader: Box<dyn Reader>,
}

trait Reader {
    fn region(&mut self, level: usize, bounds: [u32; 4]) -> Result<RgbaImage>;
    fn associated(&mut self, name: &str) -> Result<RgbaImage>;
    fn preview(
        &mut self,
        _level: usize,
        _size: [u32; 2],
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<RgbaImage>> {
        Ok(None)
    }
}

impl Slide {
    pub fn probe(path: &Path) -> Result<Option<Self>> {
        let mut header = [0; 132];
        let mut file = File::open(path)?;
        let mut len = 0;
        while len < header.len() {
            let n = file.read(&mut header[len..])?;
            if n == 0 {
                break;
            }
            len += n;
        }
        if len >= 7 && &header[4..7] == b"KFB" {
            return kfb::open(path).map(Some);
        }

        // A Part 10 DICOM preamble can carry a TIFF header. Keep OpenSlide
        // detection for actual DICOM WSI, then defer ordinary DICOM to its reader.
        let dicom_preamble = len >= 132 && &header[128..] == b"DICM";
        let is_tiff = !dicom_preamble
            && len >= 4
            && matches!(&header[..4], b"II*\0" | b"MM\0*" | b"II+\0" | b"MM\0+");
        let hint = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match slide::probe(path) {
            Ok(Some(slide)) => return Ok(Some(slide)),
            Err(err) if is_tiff && matches!(hint.as_str(), "tif" | "tiff" | "") => {
                return tiff_file::open(path)
                    .map(Some)
                    .with_context(|| format!("OpenSlide：{err:#}"));
            }
            Err(err)
                if is_tiff
                    || matches!(
                        hint.as_str(),
                        "svs" | "ndpi" | "scn" | "bif" | "mrxs" | "vms" | "vmu"
                    ) =>
            {
                return Err(err);
            }
            _ => {}
        }
        if is_tiff {
            return tiff_file::open(path).map(Some);
        }
        Ok(None)
    }

    pub fn tile(&mut self, tile: Tile) -> Result<RgbaImage> {
        let info = *self.info.levels.get(tile.level).context(Text::pair(
            "WSI 层级不存在",
            "Slide pyramid level not found",
        ))?;
        ensure!(
            tile.x < info.width.div_ceil(TILE) && tile.y < info.height.div_ceil(TILE),
            Text::pair("WSI 图块超出范围", "Tile is outside the slide bounds")
        );
        self.reader.region(tile.level, tile.bounds(info))
    }

    pub fn associated(&mut self, name: &str) -> Result<RgbaImage> {
        self.reader.associated(name)
    }

    pub fn preview(&mut self, cancelled: impl Fn() -> bool) -> Result<RgbaImage> {
        let index = self
            .info
            .levels
            .iter()
            .rposition(|level| level.width.max(level.height) >= 512)
            .unwrap_or(0);
        let level = self.info.levels[index];
        let [width, height] = preview_size(level.width, level.height);
        if let Some(preview) = self.reader.preview(index, [width, height], &cancelled)? {
            return Ok(preview);
        }
        let mut result = RgbaImage::new(width, height);
        let tile_columns = level.width.div_ceil(TILE);
        let tile_rows = level.height.div_ceil(TILE);
        // On a large single-level image, bound initial I/O by sampling the whole
        // slide more sparsely. The regular visible tiles then fill in the view.
        if u64::from(tile_columns) * u64::from(tile_rows) > 256 {
            return self.sample_preview(index, level, width, height, cancelled);
        }
        for tile_y in 0..tile_rows {
            for tile_x in 0..tile_columns {
                ensure!(!cancelled(), Text::pair("读取已取消", "Read canceled"));
                let tile = Tile {
                    level: index,
                    x: tile_x,
                    y: tile_y,
                };
                let image = self.tile(tile)?;
                let x_start = u64::from(tile_x * TILE) * u64::from(width);
                let x_end =
                    u64::from((tile_x * TILE + image.width()).min(level.width)) * u64::from(width);
                let y_start = u64::from(tile_y * TILE) * u64::from(height);
                let y_end = u64::from((tile_y * TILE + image.height()).min(level.height))
                    * u64::from(height);
                for y in y_start.div_ceil(u64::from(level.height))
                    ..y_end.div_ceil(u64::from(level.height))
                {
                    for x in x_start.div_ceil(u64::from(level.width))
                        ..x_end.div_ceil(u64::from(level.width))
                    {
                        let src_x =
                            (x * u64::from(level.width) / u64::from(width)) as u32 - tile_x * TILE;
                        let src_y = (y * u64::from(level.height) / u64::from(height)) as u32
                            - tile_y * TILE;
                        result.put_pixel(x as u32, y as u32, *image.get_pixel(src_x, src_y));
                    }
                }
            }
        }
        Ok(result)
    }

    fn sample_preview(
        &mut self,
        index: usize,
        level: Level,
        width: u32,
        height: u32,
        cancelled: impl Fn() -> bool,
    ) -> Result<RgbaImage> {
        let columns = width.min(12);
        let rows = height.min(12);
        let mut samples = RgbaImage::new(columns, rows);
        for y in 0..rows {
            let mut tiles = HashMap::new();
            for x in 0..columns {
                ensure!(!cancelled(), Text::pair("读取已取消", "Read canceled"));
                let src_x = ((u64::from(2 * x + 1) * u64::from(level.width))
                    / u64::from(2 * columns)) as u32;
                let src_y =
                    ((u64::from(2 * y + 1) * u64::from(level.height)) / u64::from(2 * rows)) as u32;
                let tile = Tile {
                    level: index,
                    x: src_x / TILE,
                    y: src_y / TILE,
                };
                let pixels = match tiles.entry(tile) {
                    std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::hash_map::Entry::Vacant(entry) => {
                        entry.insert(self.tile(tile)?)
                    }
                };
                samples.put_pixel(x, y, *pixels.get_pixel(src_x % TILE, src_y % TILE));
            }
        }
        Ok(samples)
    }
}

fn preview_size(width: u32, height: u32) -> [u32; 2] {
    let factor = (width.max(height) as f64 / 1024.0).max(1.0);
    [
        (width as f64 / factor).round().max(1.0) as u32,
        (height as f64 / factor).round().max(1.0) as u32,
    ]
}

fn checked_pixels(width: u32, height: u32) -> Result<usize> {
    let count = u64::from(width) * u64::from(height);
    ensure!(
        count > 0 && count <= (MAX_IMAGE_BYTES / 4) as u64,
        Text::pair(
            format!("影像区域尺寸超出解码预算：{width} × {height}"),
            format!("Image region exceeds the decoder’s size limit ({width} × {height})")
        )
    );
    Ok(count as usize)
}

enum ColorTransform {
    Rgba(lcms2::Transform<[u8; 4], [u8; 4]>),
    Gray(lcms2::Transform<u8, [u8; 3]>),
}

fn color_transform(profile: &[u8]) -> Result<ColorTransform> {
    use lcms2::{ColorSpaceSignature, Flags, Intent, PixelFormat, Transform};
    let input = lcms2::Profile::new_icc(profile)
        .context(Text::pair("ICC 配置无效", "Invalid ICC profile"))?;
    let output = lcms2::Profile::new_srgb();
    let result = if input.color_space() == ColorSpaceSignature::GrayData {
        Transform::new(
            &input,
            PixelFormat::GRAY_8,
            &output,
            PixelFormat::RGB_8,
            Intent::Perceptual,
        )
        .map(ColorTransform::Gray)
    } else {
        Transform::new_flags(
            &input,
            PixelFormat::RGBA_8,
            &output,
            PixelFormat::RGBA_8,
            Intent::Perceptual,
            Flags::COPY_ALPHA,
        )
        .map(ColorTransform::Rgba)
    };
    result.context(Text::pair(
        "无法转换 ICC 色彩空间",
        "ICC color conversion failed",
    ))
}

fn apply_color(image: &mut RgbaImage, transform: Option<&ColorTransform>) {
    let Some(transform) = transform else { return };
    let (pixels, remainder) = image.as_mut().as_chunks_mut::<4>();
    debug_assert!(remainder.is_empty());
    match transform {
        ColorTransform::Rgba(transform) => transform.transform_in_place(pixels),
        ColorTransform::Gray(transform) => {
            let mut gray = [0u8; 1024];
            let mut rgb = [[0u8; 3]; 1024];
            for chunk in pixels.chunks_mut(1024) {
                for (out, pixel) in gray.iter_mut().zip(chunk.iter()) {
                    *out = pixel[0];
                }
                transform.transform_pixels(&gray[..chunk.len()], &mut rgb[..chunk.len()]);
                for (pixel, color) in chunk.iter_mut().zip(rgb) {
                    pixel[..3].copy_from_slice(&color);
                }
            }
        }
    }
}

fn valid_mpp(x: f64, y: f64) -> Option<[f64; 2]> {
    (x.is_finite() && y.is_finite() && x > 0.0 && y > 0.0).then_some([x, y])
}

fn from_argb(width: u32, height: u32, pixels: Vec<u32>) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let [alpha, r, g, b] = pixels[y as usize * width as usize + x as usize].to_be_bytes();
        let unpremultiply = |v: u8| {
            if alpha == 0 {
                0
            } else {
                ((u32::from(v) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255) as u8
            }
        };
        Rgba([unpremultiply(r), unpremultiply(g), unpremultiply(b), alpha])
    })
}
