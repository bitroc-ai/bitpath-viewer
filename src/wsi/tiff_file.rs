use super::{
    ColorTransform, Info, Level, MAX_IMAGE_BYTES, Reader, Slide, apply_color, checked_pixels,
    color_transform, valid_mpp,
};
use crate::i18n::Text;
use anyhow::{Context, Result, bail, ensure};
use image::{Rgba, RgbaImage};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use tiff::{
    ColorType,
    decoder::{Decoder, DecodingResult, Limits, ifd::Value},
    tags::Tag,
};

/// Replace the header's first directory pointer to decode a SubIFD with the
/// same decoder as a top-level image. All data offsets remain file-relative.
struct Input {
    file: BufReader<File>,
    header: Vec<u8>,
}

impl Read for Input {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let at = self.file.stream_position()? as usize;
        let n = self.file.read(buf)?;
        if at < self.header.len() {
            let len = n.min(self.header.len() - at);
            buf[..len].copy_from_slice(&self.header[at..at + len]);
        }
        Ok(n)
    }
}

impl Seek for Input {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

type TiffDecoder = Decoder<Input>;

fn decoder(path: &Path, offset: Option<u64>) -> Result<TiffDecoder> {
    let mut file = BufReader::new(File::open(path)?);
    let mut header = Vec::new();
    if let Some(offset) = offset {
        let mut magic = [0; 4];
        file.read_exact(&mut magic)?;
        let le = &magic[..2] == b"II";
        let version = if le {
            u16::from_le_bytes([magic[2], magic[3]])
        } else {
            u16::from_be_bytes([magic[2], magic[3]])
        };
        header.extend(magic);
        if version == 43 {
            let mut extra = [0; 4];
            file.read_exact(&mut extra)?;
            header.extend(extra);
            header.extend(if le {
                offset.to_le_bytes()
            } else {
                offset.to_be_bytes()
            });
        } else {
            let offset = u32::try_from(offset)?;
            header.extend(if le {
                offset.to_le_bytes()
            } else {
                offset.to_be_bytes()
            });
        }
        file.rewind()?;
    }
    let mut limits = Limits::default();
    limits.decoding_buffer_size = MAX_IMAGE_BYTES;
    limits.intermediate_buffer_size = MAX_IMAGE_BYTES;
    limits.ifd_value_size = 16 * 1024 * 1024;
    Ok(Decoder::new(Input { file, header })?.with_limits(limits))
}

struct Tiff {
    path: PathBuf,
    offsets: Vec<u64>,
    decoder: TiffDecoder,
    current: usize,
    color: Option<ColorTransform>,
    base_profile: Option<Vec<u8>>,
    last_chunk: Option<(u32, RgbaImage)>,
}

fn subifds(decoder: &mut TiffDecoder) -> Result<Vec<u64>> {
    fn offset(v: Value) -> Result<u64> {
        Ok(match v {
            Value::Ifd(n) => n.into(),
            Value::IfdBig(n) => n,
            other => other.into_u64()?,
        })
    }
    Ok(match decoder.find_tag(Tag::SubIfd)? {
        Some(Value::List(items)) => items.into_iter().map(offset).collect::<Result<_>>()?,
        Some(item) => vec![offset(item)?],
        None => vec![],
    })
}

fn profile(decoder: &mut TiffDecoder) -> Result<Option<Vec<u8>>> {
    Ok(decoder
        .find_tag(Tag::IccProfile)?
        .map(Value::into_u8_vec)
        .transpose()?)
}

pub(super) fn open(path: &Path) -> Result<Slide> {
    let mut root = decoder(path, None)?;
    let (width, height) = root.dimensions()?;
    ensure!(
        width > 0 && height > 0,
        Text::pair("TIFF 尺寸无效", "Invalid TIFF dimensions")
    );
    let base = root
        .ifd_pointer()
        .context(Text::pair(
            "TIFF 缺少图像目录",
            "Missing TIFF image directory",
        ))?
        .0;
    let unit = match root.find_tag_unsigned::<u16>(Tag::ResolutionUnit)? {
        Some(2) => Some(25_400.0),
        Some(3) => Some(10_000.0),
        _ => None,
    };
    let resolution = |v: Value| match v {
        Value::Rational(n, d) => Some(f64::from(n) / f64::from(d)),
        other => other.into_f64().ok(),
    };
    let mpp = unit.and_then(|unit| {
        valid_mpp(
            unit / resolution(root.find_tag(Tag::XResolution).ok()??)?,
            unit / resolution(root.find_tag(Tag::YResolution).ok()??)?,
        )
    });
    let base_profile = profile(&mut root)?;
    let mut levels = vec![(
        base,
        Level {
            width,
            height,
            downsample: [1.0; 2],
        },
    )];
    let mut scanned = HashSet::from([base]);
    let mut pending = subifds(&mut root)?;
    while root.more_images() {
        root.next_image()?;
        let offset = root
            .ifd_pointer()
            .context(Text::pair(
                "TIFF 缺少图像目录",
                "Missing TIFF image directory",
            ))?
            .0;
        ensure!(
            scanned.insert(offset) && scanned.len() <= 256,
            Text::pair(
                "TIFF 图像目录链超出预算",
                "TIFF directory chain is cyclic or exceeds the scan limit"
            )
        );
        add_level(&mut levels, &mut root, offset, width, height, false)?;
        pending.extend(subifds(&mut root)?);
    }
    while let Some(offset) = pending.pop() {
        if !scanned.insert(offset) {
            continue;
        }
        ensure!(
            scanned.len() <= 256,
            Text::pair("TIFF SubIFD 数量超出预算", "Too many TIFF subdirectories")
        );
        let mut child = decoder(path, Some(offset))?;
        add_level(&mut levels, &mut child, offset, width, height, true)?;
        pending.extend(subifds(&mut child)?);
    }
    levels.sort_by(|a, b| a.1.downsample[0].total_cmp(&b.1.downsample[0]));
    levels.dedup_by_key(|(_, level)| (level.width, level.height));
    let (offsets, levels) = levels.into_iter().unzip();
    let color = base_profile.as_deref().map(color_transform).transpose()?;
    let info = Info {
        format: "TIFF".to_owned(),
        levels,
        mpp,
        associated: vec![],
        has_icc: color.is_some(),
    };
    root.seek_to_image(0)?;
    let reader = Tiff {
        path: path.to_owned(),
        offsets,
        decoder: root,
        current: 0,
        color,
        base_profile,
        last_chunk: None,
    };
    Ok(Slide {
        info,
        reader: Box::new(reader),
    })
}

fn add_level(
    levels: &mut Vec<(u64, Level)>,
    image: &mut TiffDecoder,
    offset: u64,
    base_width: u32,
    base_height: u32,
    child: bool,
) -> Result<()> {
    let (width, height) = image.dimensions()?;
    if width == 0 || height == 0 || width >= base_width || height >= base_height {
        return Ok(());
    }
    let ds = [
        f64::from(base_width) / f64::from(width),
        f64::from(base_height) / f64::from(height),
    ];
    let kind = image
        .find_tag_unsigned::<u32>(Tag::NewSubfileType)?
        .unwrap_or(0);
    let proportional = (ds[0] / ds[1] - 1.0).abs() < 0.04;
    if kind & 4 == 0 && (kind & 1 != 0 || ((child || kind == 0) && proportional)) {
        levels.push((
            offset,
            Level {
                width,
                height,
                downsample: ds,
            },
        ));
    }
    Ok(())
}

impl Tiff {
    fn select(&mut self, level: usize) -> Result<()> {
        if level != self.current {
            let mut decoder = decoder(&self.path, Some(self.offsets[level]))?;
            let profile = profile(&mut decoder)?;
            self.color = profile
                .as_deref()
                .or(self.base_profile.as_deref())
                .map(color_transform)
                .transpose()?;
            self.decoder = decoder;
            self.current = level;
            self.last_chunk = None;
        }
        Ok(())
    }

    fn chunk(&mut self, index: u32, per_plane: u32) -> Result<&RgbaImage> {
        if self
            .last_chunk
            .as_ref()
            .is_none_or(|(old, _)| *old != index)
        {
            self.last_chunk = None;
            let (w, h) = self.decoder.chunk_data_dimensions(index);
            checked_pixels(w, h)?;
            let color = self.decoder.colortype()?;
            let planar = self
                .decoder
                .find_tag_unsigned::<u16>(Tag::PlanarConfiguration)?
                .unwrap_or(1)
                == 2;
            let extras = self
                .decoder
                .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)?
                .unwrap_or_default();
            let channels = match color {
                ColorType::Gray(_) | ColorType::Palette(_) => 1,
                ColorType::RGB(_) | ColorType::YCbCr(_) => 3,
                ColorType::RGBA(_) | ColorType::CMYK(_) => 4,
                ColorType::CMYKA(_) => 5,
                ColorType::Multiband { num_samples, .. } => usize::from(num_samples),
                other => bail!(Text::pair(
                    format!("TIFF 色彩类型暂无法显示：{other:?}"),
                    format!("Unsupported TIFF color type: {other:?}")
                )),
            };
            ensure!(
                (1..=5).contains(&channels),
                Text::pair("TIFF 通道数超出显示范围", "Unsupported TIFF channel count")
            );
            let planes = if planar { channels } else { 1 };
            let mut data = Vec::with_capacity(planes);
            let bits = self
                .decoder
                .find_tag_unsigned_vec::<u16>(Tag::BitsPerSample)?
                .and_then(|b| b.first().copied())
                .unwrap_or(1);
            ensure!(
                u64::from(w) * u64::from(h) * channels as u64 * u64::from(bits.div_ceil(8))
                    <= MAX_IMAGE_BYTES as u64,
                Text::pair(
                    "TIFF 图块的通道数据超出解码预算",
                    "TIFF tile data exceeds the decoder’s memory limit"
                )
            );
            for plane in 0..planes {
                let chunk = per_plane
                    .checked_mul(plane as u32)
                    .and_then(|n| index.checked_add(n))
                    .context(Text::pair("TIFF 图块索引溢出", "TIFF tile index overflow"))?;
                data.push(self.decoder.read_chunk(chunk).with_context(|| {
                    Text::pair(format!("TIFF 图块 {chunk}"), format!("TIFF tile {chunk}"))
                })?);
            }
            let palette = if matches!(color, ColorType::Palette(_)) {
                self.decoder.find_tag_unsigned_vec::<u16>(Tag::ColorMap)?
            } else {
                None
            };
            let alpha_associated = extras.first() == Some(&1);
            let jpeg = self
                .decoder
                .find_tag_unsigned::<u16>(Tag::Compression)?
                .unwrap_or(1)
                == 7;
            let pixels = RgbaImage::from_fn(w, h, |x, y| {
                let i = (y as usize * w as usize) + x as usize;
                let packed = y as usize
                    * (w as usize * if planar { 1 } else { channels } * usize::from(bits))
                        .div_ceil(8);
                let get = |channel: usize| {
                    if bits < 8 {
                        let bit = (x as usize * if planar { 1 } else { channels }
                            + if planar { 0 } else { channel })
                            * usize::from(bits);
                        return packed_sample(
                            &data[if planar { channel } else { 0 }],
                            packed + bit / 8,
                            bit % 8,
                            bits,
                        );
                    }
                    let (plane, at) = if planar {
                        (channel, i)
                    } else {
                        (0, i * channels + channel)
                    };
                    sample(&data[plane], at, bits)
                };
                let a = get(0);
                let mut rgba = match color {
                    ColorType::RGB(_) => [a, get(1), get(2), 255],
                    ColorType::RGBA(_) => [
                        a,
                        get(1),
                        get(2),
                        if matches!(extras.first(), Some(1 | 2)) {
                            get(3)
                        } else {
                            255
                        },
                    ],
                    ColorType::YCbCr(_) if jpeg => [a, get(1), get(2), 255],
                    ColorType::YCbCr(_) => {
                        let (y, cb, cr) = (
                            f32::from(a),
                            f32::from(get(1)) - 128.0,
                            f32::from(get(2)) - 128.0,
                        );
                        [
                            (y + 1.402 * cr) as u8,
                            (y - 0.344_136 * cb - 0.714_136 * cr) as u8,
                            (y + 1.772 * cb) as u8,
                            255,
                        ]
                    }
                    ColorType::Palette(_) => {
                        let max = (1usize << bits.min(16)) - 1;
                        let index = if bits > 8 {
                            match &data[0] {
                                DecodingResult::U16(raw) => usize::from(raw[i]),
                                _ => 0,
                            }
                        } else {
                            (usize::from(a) * max + 127) / 255
                        };
                        let component = |c| {
                            palette
                                .as_ref()
                                .and_then(|p| p.get(index + c * (max + 1)))
                                .map_or(0, |v| (v >> 8) as u8)
                        };
                        [component(0), component(1), component(2), 255]
                    }
                    ColorType::CMYK(_) | ColorType::CMYKA(_) => {
                        let ink =
                            |c: u8| ((u16::from(255 - c) * u16::from(255 - get(3))) / 255) as u8;
                        [
                            ink(a),
                            ink(get(1)),
                            ink(get(2)),
                            if channels == 5 { get(4) } else { 255 },
                        ]
                    }
                    ColorType::Multiband { .. }
                        if channels > 1 && matches!(extras.first(), Some(1 | 2)) =>
                    {
                        [a, a, a, get(1)]
                    }
                    _ => [a, a, a, 255],
                };
                if alpha_associated && rgba[3] > 0 && rgba[3] < 255 {
                    let alpha = u16::from(rgba[3]);
                    for c in &mut rgba[..3] {
                        *c = (u16::from(*c) * 255 / alpha).min(255) as u8;
                    }
                }
                Rgba(rgba)
            });
            let mut pixels = pixels;
            apply_color(&mut pixels, self.color.as_ref());
            self.last_chunk = Some((index, pixels));
        }
        Ok(&self.last_chunk.as_ref().unwrap().1)
    }
}

fn packed_sample(data: &DecodingResult, offset: usize, bit: usize, bits: u16) -> u8 {
    let DecodingResult::U8(data) = data else {
        return 0;
    };
    let word = u16::from_be_bytes([
        *data.get(offset).unwrap_or(&0),
        *data.get(offset + 1).unwrap_or(&0),
    ]);
    let mask = (1 << bits) - 1;
    (((word >> (16 - bit - usize::from(bits))) & mask) * 255 / mask) as u8
}

fn sample(data: &DecodingResult, i: usize, bits: u16) -> u8 {
    use DecodingResult::*;
    let unsigned = |v: u64| (v >> bits.saturating_sub(8)) as u8;
    match data {
        U8(v) => v[i],
        U16(v) => unsigned(v[i].into()),
        U32(v) => unsigned(v[i].into()),
        U64(v) => unsigned(v[i]),
        I8(v) => (v[i] as u8) ^ 0x80,
        I16(v) => unsigned(u64::from((v[i] as u16) ^ 0x8000)),
        I32(v) => unsigned(u64::from((v[i] as u32) ^ 0x8000_0000)),
        I64(v) => unsigned((v[i] as u64) ^ (1 << 63)),
        F16(v) => (v[i].to_f32() * 255.0) as u8,
        F32(v) => (v[i] * 255.0) as u8,
        F64(v) => (v[i] * 255.0) as u8,
    }
}

impl Reader for Tiff {
    fn region(&mut self, level: usize, [x, y, w, h]: [u32; 4]) -> Result<RgbaImage> {
        self.select(level)?;
        let (cw, ch) = self.decoder.chunk_dimensions();
        let (iw, ih) = self.decoder.dimensions()?;
        ensure!(
            cw > 0 && ch > 0,
            Text::pair(
                "TIFF 图块或条带尺寸无效",
                "Invalid TIFF tile or strip dimensions"
            )
        );
        let across = iw.div_ceil(cw);
        let per_plane = across
            .checked_mul(ih.div_ceil(ch))
            .context(Text::pair("TIFF 图块数量溢出", "TIFF tile count overflow"))?;
        let mut result = RgbaImage::new(w, h);
        for ty in y / ch..=(y + h - 1) / ch {
            for tx in x / cw..=(x + w - 1) / cw {
                let chunk = self.chunk(ty * across + tx, per_plane)?;
                let left = tx * cw;
                let top = ty * ch;
                for py in y.max(top)..(y + h).min(top + chunk.height()) {
                    for px in x.max(left)..(x + w).min(left + chunk.width()) {
                        result.put_pixel(px - x, py - y, *chunk.get_pixel(px - left, py - top));
                    }
                }
            }
        }
        Ok(result)
    }

    fn preview(
        &mut self,
        level: usize,
        [w, h]: [u32; 2],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<RgbaImage>> {
        self.select(level)?;
        let (cw, ch) = self.decoder.chunk_dimensions();
        let (iw, ih) = self.decoder.dimensions()?;
        ensure!(
            cw > 0 && ch > 0,
            Text::pair(
                "TIFF 图块或条带尺寸无效",
                "Invalid TIFF tile or strip dimensions"
            )
        );
        let across = iw.div_ceil(cw);
        let down = ih.div_ceil(ch);
        let per_plane = across
            .checked_mul(down)
            .context(Text::pair("TIFF 图块数量溢出", "TIFF tile count overflow"))?;
        let reads = u64::from(across.min(w)) * u64::from(down.min(h));
        let estimated_pixels = reads.saturating_mul(u64::from(cw.min(iw)) * u64::from(ch.min(ih)));
        if reads > 4096 || estimated_pixels > 100_000_000 {
            return Ok(None);
        }
        let groups = |target: u32, native: u32, chunk: u32| {
            let mut groups: Vec<Vec<(u32, u32)>> = Vec::new();
            let mut previous = None;
            for output in 0..target {
                let source = (u64::from(output) * u64::from(native) / u64::from(target)) as u32;
                if previous != Some(source / chunk) {
                    groups.push(Vec::new());
                    previous = Some(source / chunk);
                }
                groups.last_mut().unwrap().push((output, source));
            }
            groups
        };
        let x = groups(w, iw, cw);
        let y = groups(h, ih, ch);
        let mut result = RgbaImage::new(w, h);
        for row in &y {
            for column in &x {
                ensure!(!cancelled(), Text::pair("读取已取消", "Read canceled"));
                let ty = row[0].1 / ch;
                let tx = column[0].1 / cw;
                let pixels = self.chunk(ty * across + tx, per_plane)?;
                for &(dy, sy) in row {
                    for &(dx, sx) in column {
                        result.put_pixel(dx, dy, *pixels.get_pixel(sx % cw, sy % ch));
                    }
                }
            }
        }
        Ok(Some(result))
    }

    fn associated(&mut self, _name: &str) -> Result<RgbaImage> {
        bail!(Text::pair(
            "TIFF 无关联图",
            "This TIFF has no associated images"
        ))
    }
}
