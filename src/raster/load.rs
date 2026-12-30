//! The source worker owns all decoders. Preview rows are in display orientation,
//! while the camera and inspection always use full-resolution coordinates.
use super::{Metadata, Pixels, Raster, bands, png_rows, read_samples, webp};
use crate::i18n::Text;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
    metadata::Orientation,
};
use std::{
    collections::VecDeque,
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

type Size = (u32, u32);
const SMALL: u64 = 1 << 24;
pub(super) const FULL: u64 = 1 << 26;
pub(super) const MAX_BYTES: u64 = 256 << 20;
pub(super) const MAX_PIXELS: u64 = 1 << 28;
pub(super) const MAX_SIDE: u32 = 1 << 20;

pub(super) fn budget_error() -> Text {
    Text::pair("图片超出解码内存限制", "Image exceeds the decode budget")
}
fn changed() -> Text {
    Text::pair("图片在加载过程中已更改", "Image changed during loading")
}

#[derive(Clone, Copy)]
pub struct Budget {
    pub(super) low: bool,
    edge: u32,
}
impl Budget {
    pub fn for_window(ctx: &egui::Context) -> Self {
        let low = std::thread::available_parallelism().is_ok_and(|n| n.get() <= 4)
            || memory_bytes().is_some_and(|n| n <= 8 << 30);
        let edge = ctx.input(|i| {
            let window = (i.content_rect().size().max_elem() * i.pixels_per_point()).round() as u32;
            window
                .clamp(if low { 1024 } else { 1536 }, if low { 1280 } else { 1920 })
                .min(i.max_texture_side as u32)
        });
        Self { low, edge }
    }

    fn target(self, (w, h): Size) -> Size {
        let edge = self.edge.min(w.max(h)).max(1);
        let scale = |a| ((a as f64 * edge as f64 / w.max(h) as f64).round() as u32).max(1);
        (scale(w), scale(h))
    }
    pub(super) fn tile_count(self) -> usize {
        if self.low { 32 } else { 96 }
    }
}
#[cfg(target_os = "macos")]
fn memory_bytes() -> Option<u64> {
    let mut size = 0u64;
    let mut len = size_of::<u64>();
    // SAFETY: hw.memsize returns a u64 in the caller-supplied buffer.
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut size as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && len == size_of::<u64>()).then_some(size)
}
#[cfg(windows)]
fn memory_bytes() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut info = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: initialized length and writable MEMORYSTATUSEX for this call.
    (unsafe { GlobalMemoryStatusEx(&mut info) } != 0).then_some(info.ullTotalPhys)
}
#[cfg(not(any(windows, target_os = "macos")))]
fn memory_bytes() -> Option<u64> {
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    path: PathBuf,
    bytes: u64,
    modified: Option<SystemTime>,
    size: Size,
    format: ImageFormat,
}
impl Key {
    pub fn detail(&self, cancelled: &dyn Fn() -> bool) -> Result<Raster> {
        ensure!(!cancelled(), "Cancelled");
        let source = probe(&self.path)?.context(changed())?;
        ensure!(source.key == *self, changed());
        source.full(cancelled)
    }
}

pub struct Source {
    key: Key,
    decoder: Box<dyn ImageDecoder>,
    orientation: Orientation,
    metadata: Metadata,
    rows: bool,
    rgb8: bool,
}

pub fn probe(path: &Path) -> Result<Option<Source>> {
    let file = File::open(path)?;
    let stat = file.metadata()?;
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let Some(format @ (ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)) = reader.format()
    else {
        return Ok(None);
    };
    // image's JPEG constructor buffers the compressed file before returning dimensions.
    if format != ImageFormat::Png {
        ensure!(stat.len() <= MAX_BYTES, budget_error());
    }
    // Only still WebP images can use our incremental libwebp path. The image
    // decoder also handles the composited first frame of animated WebP.
    let (mut decoder, animated_webp): (Box<dyn ImageDecoder>, _) = if format == ImageFormat::WebP {
        let decoder = image::codecs::webp::WebPDecoder::new(reader.into_inner())?;
        let animated = decoder.has_animation();
        (Box::new(decoder), animated)
    } else {
        let mut reader = reader;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        reader.limits(limits);
        (Box::new(reader.into_decoder()?), false)
    };
    let (w, h) = decoder.dimensions();
    let count = u64::from(w) * u64::from(h);
    ensure!(
        (1..=MAX_PIXELS).contains(&count) && w.max(h) <= MAX_SIDE,
        budget_error()
    );
    let mut metadata = Metadata::default();
    metadata.add(
        "文件名",
        "File name",
        path.file_name().unwrap_or_default().to_string_lossy(),
    );
    metadata.add("文件大小", "File size", format!("{} B", stat.len()));
    metadata.add("原始尺寸", "Stored dimensions", format!("{w} × {h} px"));
    if animated_webp {
        metadata.0.push((
            "动态 WebP",
            "Animated WebP",
            Text::pair("首帧", "First frame"),
        ));
    }
    let mut rows = count > SMALL && format == ImageFormat::WebP && !animated_webp;
    let mut rgb8 = false;
    if format != ImageFormat::Png {
        let color = decoder.color_type();
        metadata.add("解码像素", "Decoded pixels", format!("{color:?}"));
        metadata.add(
            "解码位深",
            "Decoded sample depth",
            format!(
                "{} bit",
                color.bits_per_pixel() / u16::from(color.channel_count())
            ),
        );
    } else if count > SMALL {
        let png = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
        let info = png.info();
        ensure!((info.width, info.height) == (w, h), changed());
        ensure!(
            info.animation_control.is_none(),
            Text::pair("仅支持静态 PNG", "Only static PNG images are supported")
        );
        rows = !info.interlaced;
        rgb8 = rows
            && info.bit_depth == png::BitDepth::Eight
            && matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba);
        if rows {
            metadata.png(info);
        }
    }
    if let Ok(Some(bytes)) = decoder.exif_metadata() {
        metadata.exif(bytes);
    }
    if let Ok(Some(profile)) = decoder.icc_profile() {
        metadata.add("ICC 配置", "ICC profile", format!("{} B", profile.len()));
    }
    let orientation = if format == ImageFormat::Jpeg {
        decoder.orientation()?
    } else {
        Orientation::NoTransforms
    };
    let size = if orientation.to_exif() >= 5 {
        (h, w)
    } else {
        (w, h)
    };
    if size != (w, h) {
        metadata.add("显示尺寸", "Display dimensions", format!("{h} × {w} px"));
    }
    let key = Key {
        path: path.to_owned(),
        bytes: stat.len(),
        modified: stat.modified().ok(),
        size,
        format,
    };
    Ok(Some(Source {
        key,
        decoder,
        metadata,
        orientation,
        rows,
        rgb8,
    }))
}

#[derive(Clone)]
pub struct Strip {
    pub(super) size: Size,
    pub(super) format: ImageFormat,
    pub(super) target: Size,
    pub(super) y: u32,
    pub(super) pixels: Arc<egui::ColorImage>,
}

// In-process only. Entries share the immutable strips already queued for upload.
#[derive(Default)]
pub struct Cache(VecDeque<(Key, Vec<Strip>)>);
impl Cache {
    fn remember(&mut self, key: Key, strips: Vec<Strip>, budget: Budget) {
        if key.modified.is_none() {
            return;
        }
        self.0.retain(|(k, _)| k.path != key.path);
        self.0.push_front((key, strips));
        let mut free = if budget.low { 12 << 20 } else { 32 << 20 };
        self.0.retain(|(_, rows)| {
            let bytes = rows
                .iter()
                .map(|s| s.pixels.pixels.len() * 4)
                .sum::<usize>();
            if bytes > free {
                return false;
            }
            free -= bytes;
            true
        });
    }
}

impl Source {
    fn count(&self) -> u64 {
        u64::from(self.key.size.0) * u64::from(self.key.size.1)
    }
    fn can_detail(&self) -> bool {
        self.count() <= FULL && self.decoder.total_bytes() <= MAX_BYTES
    }
    fn needs_bands(&self) -> bool {
        self.rgb8 && !self.can_detail()
    }
    fn result(self, pixels: Option<Pixels>) -> Raster {
        let detail = pixels.is_none() && self.can_detail();
        Raster {
            size: self.key.size,
            format: self.key.format,
            metadata: self.metadata,
            original: pixels.map(Arc::new),
            bands: None,
            detail: detail.then_some(self.key),
        }
    }
    pub fn full(mut self, cancelled: &dyn Fn() -> bool) -> Result<Raster> {
        ensure!(!cancelled(), "Cancelled");
        if self.needs_bands() {
            let bands = png_rows::full_bands(&self.key.path, self.key.size, cancelled)?;
            let mut image = self.result(None);
            image.bands = Some(Arc::new(bands));
            return Ok(image);
        }
        ensure!(self.can_detail(), budget_error());
        let size = self.decoder.dimensions();
        let large = self.count() > SMALL;
        let mut image = if self.rgb8 {
            png_rows::full(&self.key.path, size, cancelled)?
        } else if self.rows && self.key.format == ImageFormat::WebP {
            webp::decode(&self.key.path, size, size, cancelled, &mut |_, _| {})?.into()
        } else {
            DynamicImage::from_decoder(self.decoder)?
        };
        ensure!(!cancelled(), "Cancelled");
        image.apply_orientation(self.orientation);
        ensure!(image.dimensions() == self.key.size, changed());
        let samples = if self.key.format == ImageFormat::Png && !self.rgb8 {
            read_samples(
                &self.key.path,
                size,
                &mut self.metadata,
                !self.rows,
                cancelled,
            )?
        } else {
            None
        };
        let display = if large {
            image
        } else {
            DynamicImage::ImageRgba8(image.into_rgba8())
        };
        Ok(Raster {
            size: self.key.size,
            format: self.key.format,
            metadata: self.metadata,
            original: Some(Arc::new(Pixels { display, samples })),
            bands: None,
            detail: None,
        })
    }

    pub fn load(
        self,
        budget: Budget,
        cache: &mut Cache,
        cancelled: &dyn Fn() -> bool,
        mut send: impl FnMut(Strip),
    ) -> Result<Raster> {
        ensure!(!cancelled(), "Cancelled");
        if self.count() <= SMALL {
            return self.full(cancelled);
        }
        let key = self.key.clone();
        let target = budget.target(key.size);
        // The temporary original belongs to one open document. Rebuild it
        // alongside the overview on reopen, even if we saw this path before.
        let use_bands = self.needs_bands();
        if !use_bands
            && let Some(i) = cache
                .0
                .iter()
                .position(|(k, r)| k == &key && r.first().is_some_and(|s| s.target == target))
        {
            let entry = cache.0.remove(i).unwrap();
            for s in &entry.1 {
                if cancelled() {
                    anyhow::bail!("Cancelled")
                }
                send(s.clone());
            }
            cache.0.push_front(entry);
            return Ok(self.result(None));
        }
        let mut strips = Vec::new();
        let mut emit = |y: u32, band: RgbaImage| {
            let (w, h) = band.dimensions();
            let pixels =
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], band.as_raw());
            let strip = Strip {
                size: key.size,
                format: key.format,
                target,
                y,
                pixels: Arc::new(pixels),
            };
            send(strip.clone());
            strips.push(strip);
        };
        let cacheable = key.format != ImageFormat::Png || (self.rgb8 && !use_bands);
        let image = match key.format {
            ImageFormat::Png if self.rows => {
                use png_rows::Storage;
                let mut writer = use_bands.then(|| bands::Writer::new(key.size));
                let storage = if let Some(writer) = &mut writer {
                    Storage::Bands(writer)
                } else if self.rgb8 && !budget.low && self.decoder.total_bytes() <= 160 << 20 {
                    Storage::KeepIfPossible
                } else {
                    Storage::OneRow
                };
                let display =
                    png_rows::decode(&key.path, key.size, target, storage, cancelled, &mut emit)?;
                let mut image = self.result(display.map(|display| Pixels {
                    display,
                    samples: None,
                }));
                if let Some(writer) = writer {
                    match writer.and_then(bands::Writer::finish) {
                        Ok(bands) => image.bands = Some(Arc::new(bands)),
                        Err(error) => {
                            image
                                .metadata
                                .add("高清缓存失败", "Detail cache failed", error)
                        }
                    }
                }
                image
            }
            ImageFormat::WebP if self.rows => {
                webp::decode(&key.path, key.size, target, cancelled, &mut emit)?;
                self.result(None)
            }
            _ => {
                let reduced = if key.format == ImageFormat::Jpeg {
                    jpeg_preview(
                        &key,
                        self.decoder.dimensions(),
                        self.orientation,
                        target,
                        cancelled,
                    )
                } else {
                    None
                };
                ensure!(!cancelled(), "Cancelled");
                if let Some(img) = reduced {
                    emit(0, img);
                    self.result(None)
                } else {
                    // Interlaced PNG, animated WebP and unsupported JPEG previews
                    // need a full decode, guarded by the original's sample budget.
                    let raster = self.full(cancelled)?;
                    let pixels = raster.original.as_ref().unwrap();
                    let preview = pixels
                        .display
                        .thumbnail_exact(target.0, target.1)
                        .into_rgba8();
                    emit(0, preview);
                    raster
                }
            }
        };
        ensure!(!cancelled(), "Cancelled");
        if cacheable && !strips.is_empty() {
            cache.remember(key, strips, budget);
        }
        Ok(image)
    }
}

struct Interruptible<'a>(File, &'a dyn Fn() -> bool);
impl Read for Interruptible<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if (self.1)() {
            return Err(std::io::Error::other("Cancelled"));
        }
        self.0.read(buf)
    }
}

fn jpeg_preview(
    key: &Key,
    stored: Size,
    orientation: Orientation,
    target: Size,
    cancelled: &dyn Fn() -> bool,
) -> Option<RgbaImage> {
    use jpeg_decoder::{Decoder, PixelFormat};
    let input = Interruptible(File::open(&key.path).ok()?, cancelled);
    let mut decoder = Decoder::new(BufReader::with_capacity(65536, input));
    decoder.set_max_decoding_buffer_size(64 << 20);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    if (info.width as u32, info.height as u32) != stored {
        return None;
    }
    // Progressive JPEG may require a full coefficient buffer even at reduced scale.
    if info.coding_process != jpeg_decoder::CodingProcess::DctSequential
        && u64::from(stored.0) * u64::from(stored.1) > FULL
    {
        return None;
    }
    let edge = target.0.max(target.1) as u16;
    let (w, h) = decoder.scale(edge, edge).ok()?;
    let (w, h) = (u32::from(w), u32::from(h));
    if u64::from(w) * u64::from(h) > 16 << 20 {
        return None;
    }
    let mut img = match info.pixel_format {
        PixelFormat::RGB24 => {
            DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, decoder.decode().ok()?)?)
        }
        PixelFormat::L8 => {
            DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, decoder.decode().ok()?)?)
        }
        _ => return None,
    };
    img.apply_orientation(orientation);
    Some(
        if img.dimensions() == target {
            img
        } else {
            img.thumbnail_exact(target.0, target.1)
        }
        .into_rgba8(),
    )
}

/// Exercise the same decoder and upload buffers as the window, without a GPU.
pub fn inspect_preview(path: &Path, low: bool) -> Result<()> {
    let start = std::time::Instant::now();
    let source = probe(path)?.context("Unsupported raster")?;
    let budget = Budget {
        low,
        edge: if low { 1280 } else { 1920 },
    };
    let mut first = None;
    let mut target = None;
    let mut rows = 0;
    let mut contiguous = true;
    let image = source.load(budget, &mut Cache::default(), &|| false, |strip| {
        first.get_or_insert(start.elapsed());
        target = Some(strip.target);
        contiguous &= rows == strip.y;
        rows += strip.pixels.size[1] as u32;
    })?;
    let complete = start.elapsed();
    let (w, h) = image.size;
    ensure!(
        u64::from(w) * u64::from(h) <= SMALL || target.is_some(),
        "Missing preview"
    );
    if let Some((_, height)) = target {
        ensure!(contiguous && rows == height, "Incomplete preview");
    }
    let (tw, th) = target.unwrap_or(image.size);
    println!(
        "preview: {tw} × {th} · first rows {} ms · complete {} ms · source {w} × {h} · original {}{}",
        first.unwrap_or(complete).as_millis(),
        complete.as_millis(),
        image.original.is_some() || image.bands.is_some(),
        if image.bands.is_some() {
            " (temporary bands)"
        } else {
            ""
        }
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_webp_reads_only_the_first_frame_and_avoids_the_still_decoder() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("image.webp");
        // Wrap two lossless 1 × 1 images in an animated WebP container.
        let mut data = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x12".to_vec();
        data.extend([0; 9]);
        data.extend(b"ANIM\x06\0\0\0");
        data.extend([0; 6]);
        for r in [7, 50] {
            let mut frame = std::io::Cursor::new(Vec::new());
            RgbaImage::from_pixel(1, 1, image::Rgba([r, 10, 20, 255]))
                .write_to(&mut frame, image::ImageFormat::WebP)?;
            let payload = &frame.get_ref()[12..];
            data.extend(b"ANMF");
            data.extend((16 + payload.len() as u32).to_le_bytes());
            data.extend([0; 12]);
            data.extend([100, 0, 0, 2]);
            data.extend(payload);
        }
        let len = data.len() as u32 - 8;
        data[4..8].copy_from_slice(&len.to_le_bytes());
        std::fs::write(&path, &data)?;
        let raster = probe(&path)?.unwrap().full(&|| false)?;
        assert_eq!(
            raster.original.unwrap().display.get_pixel(0, 0).0,
            [7, 10, 20, 255]
        );
        // Increase the canvas to 4097 × 4097 without allocating the pixels.
        data[24..30].copy_from_slice(&[0, 16, 0, 0, 16, 0]);
        std::fs::write(&path, data)?;
        let source = probe(&path)?.unwrap();
        assert!(source.count() > SMALL && !source.rows);
        Ok(())
    }

    #[test]
    fn png_headers_select_original_storage_within_budget() -> Result<()> {
        use png::{
            BitDepth::{Eight, Sixteen},
            ColorType::{Grayscale, Rgba},
        };
        // Empty IDAT chunks are enough for probing. No full-sized allocation
        // or temporary cache should be attempted during format detection.
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("header.png");
        let header = |w, h, color, depth| -> Result<Source> {
            let mut encoder = png::Encoder::new(File::create(&path)?, w, h);
            encoder.set_color(color);
            encoder.set_depth(depth);
            let mut writer = encoder.write_header()?;
            writer.write_chunk(png::chunk::IDAT, &[])?;
            drop(writer);
            probe(&path)?.context("Expected PNG")
        };
        assert!(header(8192, 8192, Rgba, Eight)?.can_detail());
        assert!(header(8193, 8192, Rgba, Eight)?.needs_bands());
        let gray = header(8193, 8192, Grayscale, Eight)?;
        assert!(!gray.can_detail() && !gray.needs_bands());
        assert!(gray.full(&|| false).err().unwrap().is::<Text>());
        let heavy = header(8192, 4097, Rgba, Sixteen)?;
        assert!(!heavy.can_detail() && !heavy.needs_bands());
        assert!(header(16384, 16384, Rgba, Eight)?.needs_bands());
        assert!(header(16385, 16384, Rgba, Eight).is_err());
        assert!(header(1, MAX_SIDE + 1, Grayscale, Eight).is_err());
        Ok(())
    }

    #[test]
    fn cached_preview_loads_exact_tiles_only_at_detail_scale() -> Result<()> {
        use crate::{i18n::Language, raster::View, render::Camera, source::Plan};

        let dir = tempfile::tempdir()?;
        let file = dir.path().join("marker.png");
        let (w, h) = (4097u32, 4096u32);
        {
            let mut encoder = png::Encoder::new(File::create(&file)?, w, h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_compression(png::Compression::Fastest);
            let mut writer = encoder.write_header()?;
            let mut bytes = vec![0; (w * h * 3) as usize];
            let i = ((w * (h / 2) + w / 2) * 3) as usize;
            bytes[i..i + 3].copy_from_slice(&[31, 79, 208]);
            writer.write_image_data(&bytes)?;
            writer.finish()?;
        }
        let budget = Budget {
            low: true,
            edge: 512,
        };
        let mut cache = Cache::default();
        let mut strips = vec![];
        let source = probe(&file)?.unwrap();
        let preview = source.load(budget, &mut cache, &|| false, |s| strips.push(s))?;
        assert!(preview.original.is_none());
        assert!(strips.len() > 1);
        let first = strips[0].pixels.clone();
        assert_eq!(preview.size, (w, h));
        assert!(preview.detail.is_some());
        assert_eq!(
            strips.last().unwrap().y + strips.last().unwrap().pixels.size[1] as u32,
            512
        );
        let cached = probe(&file)?
            .unwrap()
            .load(budget, &mut cache, &|| false, |s| {
                if s.y == 0 {
                    assert!(Arc::ptr_eq(&s.pixels, &first));
                }
            })?;
        let ctx = egui::Context::default();
        let mut view = View::start(&ctx, &strips[0], budget);
        for strip in strips {
            view.receive(strip);
        }
        view.finish(preview);
        let mut camera = Camera::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240., 240.));
        let draw = |view: &mut View, camera: &Camera| {
            let mut plan = None;
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response = ui.allocate_rect(rect, egui::Sense::hover());
                    plan = view.draw(ui.painter(), &response, camera, rect, Language::English);
                });
            });
            plan
        };
        camera.fit(rect, view.size());
        assert!(draw(&mut view, &camera).is_none());
        camera.actual_size(1., rect, view.size());
        let Some(Plan::RasterDetail(key)) = draw(&mut view, &camera) else {
            panic!("missing original request")
        };
        assert!(draw(&mut view, &camera).is_none());
        view.finish(key.detail(&|| false)?);
        assert_eq!(
            view.pixel(w / 2, h / 2),
            egui::Color32::from_rgb(31, 79, 208)
        );
        // Four tiles straddle the center. Low-memory devices load two at a time.
        for _ in 0..2 {
            let Some(Plan::RasterTiles(request)) = draw(&mut view, &camera) else {
                panic!("missing detail tiles")
            };
            view.tiles(&ctx, request.prepare(|| false)?);
        }
        assert!(draw(&mut view, &camera).is_none());
        std::fs::write(&file, b"replaced")?;
        assert!(cached.detail.unwrap().detail(&|| false).is_err());
        Ok(())
    }

    #[test]
    fn cache_and_preview_edges_have_hard_bounds() {
        let budget = Budget {
            low: true,
            edge: 1280,
        };
        assert_eq!(budget.target((1, 200_000)), (1, 1280));
        assert_eq!(budget.target((7680, 5760)), (1280, 960));
        assert_eq!(budget.tile_count(), 32);
        let mut cache = Cache::default();
        let pixels = Arc::new(egui::ColorImage::filled([1024, 1024], egui::Color32::BLACK));
        for i in 0..8 {
            let key = Key {
                path: format!("p{i}").into(),
                bytes: 9,
                modified: Some(SystemTime::UNIX_EPOCH),
                size: (8192, 8192),
                format: ImageFormat::Png,
            };
            cache.remember(
                key.clone(),
                vec![Strip {
                    size: key.size,
                    format: key.format,
                    target: (1024, 1024),
                    y: 0,
                    pixels: pixels.clone(),
                }],
                budget,
            );
        }
        assert_eq!(cache.0.len(), 3);
        assert_eq!(cache.0[0].0.path, Path::new("p7"));
    }
}
