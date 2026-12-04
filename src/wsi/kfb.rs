use crate::i18n::Text;
// Record layout ported from bitpath/src-tauri/src/kfb.rs.
use super::{
    Info, Level, MAX_IMAGE_BYTES, Reader, Slide, apply_color, checked_pixels, color_transform,
    valid_mpp,
};
use anyhow::{Context, Result, ensure};
use byteorder::{LittleEndian as Le, ReadBytesExt};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbaImage};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{BufReader, Cursor, Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Clone, Copy)]
struct Block {
    offset: u64,
    length: usize,
}

impl Block {
    fn new(offset: u64, length: i32, file_size: u64) -> Result<Self> {
        let length = usize::try_from(length)?;
        ensure!(
            length > 0
                && length <= MAX_IMAGE_BYTES
                && offset <= file_size
                && length as u64 <= file_size - offset,
            Text::pair(
                "KFB 图像数据长度或偏移无效",
                "Invalid KFB image data length or offset"
            )
        );
        Ok(Self { offset, length })
    }
}

type Grid = HashMap<(u32, u32), Block>;

struct Kfb {
    file: BufReader<File>,
    tile_size: u32,
    grids: Vec<Grid>,
    associated: BTreeMap<String, Block>,
    compression: String,
    file_size: u64,
}

pub(super) fn open(path: &Path) -> Result<Slide> {
    let file = File::open(path)?;
    let file_size = file.metadata()?.len();
    let mut file = BufReader::new(file);
    let mut header = [0; 92];
    file.read_exact(&mut header)?;
    ensure!(
        &header[4..7] == b"KFB",
        Text::pair("KFB 签名无效", "Invalid KFB file signature")
    );
    let mut h = Cursor::new(header);
    h.set_position(16);
    let count = u64::from(h.read_u32::<Le>()?);
    let height = h.read_u32::<Le>()?;
    let width = h.read_u32::<Le>()?;
    let compression = String::from_utf8_lossy(&header[32..36])
        .trim_matches(['\0', ' '])
        .to_owned();
    h.set_position(52);
    let macro_offset = u64::from(h.read_u32::<Le>()?);
    let label_offset = u64::from(h.read_u32::<Le>()?);
    let preview_offset = h.read_u64::<Le>()?;
    let index = h.read_u64::<Le>()?;
    let mpp = f64::from(h.read_f32::<Le>()?);
    h.set_position(88);
    let tile_size = h.read_u32::<Le>()?;
    ensure!(
        width > 0 && height > 0 && (1..=4096).contains(&tile_size),
        Text::pair(
            "KFB 图像或图块尺寸无效",
            "Invalid KFB image or tile dimensions"
        )
    );
    ensure!(
        (1..=4_000_000).contains(&count)
            && index >= 92
            && index <= file_size
            && count * 64 <= file_size - index,
        Text::pair(
            "KFB 图块索引不完整或超出预算",
            "KFB tile index is incomplete or exceeds the size limit"
        )
    );

    file.seek(SeekFrom::Start(index))?;
    let mut grids: BTreeMap<u32, Grid> = BTreeMap::new();
    let mut base = 0;
    for i in 0..count {
        let mut bytes = [0; 64];
        file.read_exact(&mut bytes)?;
        let mut record = Cursor::new(bytes);
        record.set_position(4);
        let x = record.read_u32::<Le>()?;
        let y = record.read_u32::<Le>()?;
        let w = record.read_u32::<Le>()?;
        let h = record.read_u32::<Le>()?;
        let id = i64::from(record.read_i32::<Le>()?);
        if i == 0 {
            base = id;
        }
        let level = u32::try_from((base - id) / 8_388_608)?;
        ensure!(
            level < 32
                && x % tile_size == 0
                && y % tile_size == 0
                && w > 0
                && h > 0
                && w <= tile_size
                && h <= tile_size,
            Text::pair(
                format!("KFB 图块位置或尺寸无效（记录 {i}）"),
                format!("Invalid tile position or dimensions in KFB record {i}")
            )
        );
        record.set_position(32);
        let len = record.read_i32::<Le>()?;
        let offset = index
            .checked_add_signed(record.read_i64::<Le>()?)
            .context(Text::pair("KFB 图块偏移溢出", "KFB tile offset overflow"))?;
        let block = Block::new(offset, len, file_size).with_context(|| {
            Text::pair(format!("KFB 图块记录 {i}"), format!("KFB tile record {i}"))
        })?;
        grids
            .entry(level)
            .or_default()
            .insert((x / tile_size, y / tile_size), block);
    }

    let mut levels = Vec::new();
    let mut tile_grids = Vec::new();
    for (level, grid) in grids {
        let downsample = f64::from(1u32 << level);
        levels.push(Level {
            width: (width >> level).max(1),
            height: (height >> level).max(1),
            downsample: [downsample; 2],
        });
        tile_grids.push(grid);
    }
    let mut reader = Kfb {
        file,
        tile_size,
        grids: tile_grids,
        associated: BTreeMap::new(),
        compression,
        file_size,
    };
    for (name, offset) in [
        ("macro", macro_offset),
        ("label", label_offset),
        ("preview", preview_offset),
    ] {
        if offset != 0 {
            let block = reader.associated_block(offset).with_context(|| {
                Text::pair(
                    format!("KFB 关联图 {name}"),
                    format!("KFB associated image {name}"),
                )
            })?;
            reader.associated.insert(name.to_owned(), block);
        }
    }
    let has_icc = reader.grids[0]
        .get(&(0, 0))
        .copied()
        .map(|block| {
            reader
                .bytes(block)
                .and_then(|bytes| embedded_profile(&bytes).map(|profile| profile.is_some()))
        })
        .transpose()?
        .unwrap_or(false);
    let info = Info {
        format: format!("KFB / SXS · {}", reader.compression),
        levels,
        mpp: valid_mpp(mpp, mpp),
        associated: reader.associated.keys().cloned().collect(),
        has_icc,
    };
    Ok(Slide {
        info,
        reader: Box::new(reader),
    })
}

impl Kfb {
    fn associated_block(&mut self, offset: u64) -> Result<Block> {
        ensure!(
            offset <= self.file_size && self.file_size - offset >= 52,
            Text::pair(
                "KFB 关联图记录不完整",
                "Incomplete KFB associated image record"
            )
        );
        self.file.seek(SeekFrom::Start(offset + 20))?;
        let length = self.file.read_i32::<Le>()?;
        Block::new(offset + 52, length, self.file_size)
    }

    fn bytes(&mut self, block: Block) -> Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(block.offset))?;
        let mut bytes = vec![0; block.length];
        self.file.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn decode(&mut self, block: Block) -> Result<RgbaImage> {
        let bytes = self.bytes(block)?;
        let profile = embedded_profile(&bytes)?;
        let mut image = if is_jpeg2000(&bytes) {
            let decoded = jpeg2k::DumpImage::from_bytes(&bytes).context(Text::pair(
                "读取 KFB JPEG 2000 图像头",
                "Couldn’t read the KFB JPEG 2000 header",
            ))?;
            checked_pixels(decoded.img.width(), decoded.img.height())?;
            decoded.decode().context(Text::pair(
                "解码 KFB JPEG 2000 图像",
                "Couldn’t decode the KFB JPEG 2000 image",
            ))?;
            DynamicImage::try_from(&decoded.img)?.into_rgba8()
        } else {
            let decoder = ImageReader::new(Cursor::new(&bytes))
                .with_guessed_format()?
                .into_decoder()
                .with_context(|| {
                    Text::pair(
                        format!("KFB 图像编码无法解码（头部声明：{}）", self.compression),
                        format!(
                            "Unsupported KFB image encoding (header reports {})",
                            self.compression
                        ),
                    )
                })?;
            let (w, h) = decoder.dimensions();
            checked_pixels(w, h)?;
            DynamicImage::from_decoder(decoder)?.into_rgba8()
        };
        let transform = profile.as_deref().map(color_transform).transpose()?;
        apply_color(&mut image, transform.as_ref());
        Ok(image)
    }
}

fn is_jpeg2000(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n") || bytes.starts_with(b"\xff\x4f\xff\x51")
}

fn embedded_profile(bytes: &[u8]) -> Result<Option<Vec<u8>>> {
    if is_jpeg2000(bytes) {
        return Ok(jp2_box(bytes, b"jp2h")
            .and_then(|header| jp2_box(header, b"colr"))
            .filter(|data| data.len() > 3 && matches!(data[0], 2 | 3))
            .map(|data| data[3..].to_vec()));
    }
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if reader.format().is_none() {
        return Ok(None);
    }
    Ok(reader.into_decoder()?.icc_profile()?)
}

fn jp2_box<'a>(mut bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    while bytes.len() >= 8 {
        let short = u32::from_be_bytes(bytes[..4].try_into().ok()?);
        let (header, length) = match short {
            0 => (8, bytes.len()),
            1 => (
                16,
                usize::try_from(u64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?)).ok()?,
            ),
            n => (8, n as usize),
        };
        if length < header || length > bytes.len() {
            return None;
        }
        if &bytes[4..8] == name {
            return Some(&bytes[header..length]);
        }
        bytes = &bytes[length..];
    }
    None
}

impl Reader for Kfb {
    fn region(&mut self, level: usize, [x, y, w, h]: [u32; 4]) -> Result<RgbaImage> {
        let mut result = RgbaImage::new(w, h);
        let size = self.tile_size;
        for ty in y / size..=(y + h - 1) / size {
            for tx in x / size..=(x + w - 1) / size {
                let Some(block) = self.grids[level].get(&(tx, ty)).copied() else {
                    continue;
                };
                let decoded = self.decode(block).with_context(|| {
                    Text::pair(
                        format!("KFB 层 {level} 图块 ({tx}, {ty})"),
                        format!("KFB tile ({tx}, {ty}) at level {level}"),
                    )
                })?;
                let left = tx * size;
                let top = ty * size;
                for py in y.max(top)..(y + h).min(top + decoded.height().min(size)) {
                    for px in x.max(left)..(x + w).min(left + decoded.width().min(size)) {
                        result.put_pixel(px - x, py - y, *decoded.get_pixel(px - left, py - top));
                    }
                }
            }
        }
        Ok(result)
    }

    fn associated(&mut self, name: &str) -> Result<RgbaImage> {
        let block = *self.associated.get(name).context(Text::pair(
            "KFB 关联图不存在",
            "KFB associated image not found",
        ))?;
        self.decode(block)
    }
}
