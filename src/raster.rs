mod bands;
mod canvas;
mod load;
mod metadata;
mod png_rows;
mod webp;
pub use canvas::{TileBatch, TileRequest};
pub use load::{Budget, Cache, Key, Source, Strip, inspect_preview, probe};

use crate::{
    i18n::{Language, Text},
    render::{Camera, paint_texture},
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Color32, Rect};
use image::{DynamicImage, GenericImageView, ImageFormat};
use metadata::Metadata;
use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::BufReader,
    path::Path,
    sync::Arc,
};

pub struct Raster {
    format: ImageFormat,
    size: (u32, u32),
    metadata: Metadata,
    original: Option<Arc<Pixels>>,
    // Oversized truecolor PNGs retain their rows outside the in-memory
    // original used by masks. Only the worker reads the file during viewing.
    bands: Option<Arc<bands::Bands>>,
    detail: Option<Key>,
}

struct Pixels {
    display: DynamicImage,
    // Exact PNG samples for grayscale and indexed images, including packed depths.
    samples: Option<Vec<u16>>,
}
fn read_samples(
    path: &Path,
    dimensions: (u32, u32),
    metadata: &mut Metadata,
    add_metadata: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Vec<u16>>> {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    ensure!(
        (reader.info().width, reader.info().height) == dimensions,
        "PNG dimensions changed during loading"
    );
    ensure!(
        reader.info().animation_control.is_none(),
        Text::pair("仅支持静态 PNG", "Only static PNG images are supported")
    );
    if add_metadata {
        metadata.png(reader.info());
    }
    if !matches!(
        reader.info().color_type,
        png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha | png::ColorType::Indexed
    ) {
        return Ok(None);
    }
    let (w, h) = dimensions;
    let depth = reader.info().bit_depth as usize;
    let stride = reader.info().color_type.samples();
    let mut values = Vec::new();
    values.try_reserve_exact(w as usize * h as usize)?;
    let mut seen = vec![false; 1 << 16];
    let mut unpack = |row: &[u8]| {
        for x in 0..w as usize {
            let offset = x * stride;
            let value = match depth {
                16 => u16::from_be_bytes([row[offset * 2], row[offset * 2 + 1]]),
                8 => row[offset] as u16,
                _ => {
                    ((row[offset * depth / 8] >> (8 - depth - offset * depth % 8))
                        & ((1 << depth) - 1)) as u16
                }
            };
            seen[value as usize] = true;
            values.push(value);
        }
    };
    if reader.info().interlaced {
        let bytes = reader
            .output_buffer_size()
            .ok_or_else(|| anyhow::anyhow!(Text::pair("PNG 缓冲区溢出", "PNG buffer overflow")))?;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes)?;
        data.resize(bytes, 0);
        let info = reader.next_frame(&mut data)?;
        for row in data[..info.buffer_size()].chunks_exact(info.line_size) {
            ensure!(!cancelled(), "Cancelled");
            unpack(row);
        }
    } else {
        for _ in 0..h {
            ensure!(!cancelled(), "Cancelled");
            let row = reader
                .next_row()?
                .ok_or_else(|| anyhow::anyhow!("Truncated PNG"))?;
            unpack(row.data());
        }
        reader.finish()?;
    }
    if let (Some(low), Some(high)) = (seen.iter().position(|&v| v), seen.iter().rposition(|&v| v)) {
        metadata.add("原始值范围", "Sample range", format!("{low} – {high}"));
        metadata.add(
            "不同值数量",
            "Distinct values",
            seen.iter().filter(|&&v| v).count(),
        );
    }
    Ok(Some(values))
}
impl Pixels {
    fn class_ids(&self, cancelled: impl Fn() -> bool) -> Vec<u32> {
        let mut ids = BTreeSet::new();
        'scan: for y in 0..self.display.height() {
            if cancelled() {
                return vec![];
            }
            for x in 0..self.display.width() {
                ids.insert(self.id(x, y, false));
                if ids.len() > 256 {
                    break 'scan;
                }
            }
        }
        ids.into_iter().collect()
    }
    fn id(&self, x: u32, y: u32, aura: bool) -> u32 {
        if let Some(samples) = &self.samples {
            return samples[(y * self.display.width() + x) as usize].into();
        }
        let [r, g, b, _] = self.display.get_pixel(x, y).0;
        if aura {
            u16::from_be_bytes([r, g]).into()
        } else {
            u32::from_be_bytes([0, r, g, b])
        }
    }
    fn pixel(&self, x: u32, y: u32, style: Style) -> Color32 {
        if style.mode == Mode::Original {
            let [r, g, b, a] = self.display.get_pixel(x, y).0;
            return Color32::from_rgba_unmultiplied(r, g, b, a);
        }
        let id = self.id(x, y, style.mode == Mode::Instance && style.aura);
        match style.mode {
            Mode::Binary if id != 0 => Color32::from_rgb(64, 220, 160),
            Mode::Instance if style.selected == Some(id) => Color32::YELLOW,
            _ => color(id),
        }
    }
}
impl Raster {
    pub fn inspect(&self) -> Result<String> {
        let (w, h) = self.size;
        let (x, y) = (w / 2, h / 2);
        let rgba = if let Some(bands) = &self.bands {
            bands.read_rect(x, y, 1, 1, &|| false)?.get_pixel(0, 0).0
        } else if let Some(pixels) = &self.original {
            pixels.display.get_pixel(x, y).0
        } else {
            return Ok(format!("{:?} · {w} × {h} · preview only", self.format));
        };
        let mut summary = format!(
            "{:?} · {w} × {h} · center ({x}, {y}) RGBA {rgba:?}",
            self.format
        );
        if let Some(pixels) = &self.original
            && pixels.samples.is_some()
        {
            summary.push_str(&format!(" · value {}", pixels.id(x, y, false)));
        } else if self.format == ImageFormat::Png {
            summary.push_str(&format!(
                " · Aura ID {} class {}",
                u16::from_be_bytes([rgba[0], rgba[1]]),
                rgba[2]
            ));
        }
        for (_, key, value) in &self.metadata.0 {
            summary.push_str(&format!("\n{key}: {}", value.get(Language::English)));
        }
        Ok(summary)
    }
}
#[derive(PartialEq, Eq, Copy, Clone)]
enum Mode {
    Original,
    Binary,
    Class,
    Instance,
}
fn color(id: u32) -> Color32 {
    if id == 0 {
        return Color32::from_gray(25);
    }
    let z = id.wrapping_mul(0x9e3779b9);
    let [r, g, b, _] = (z ^ (z >> 16)).wrapping_mul(0x85ebca6b).to_le_bytes();
    Color32::from_rgb(48 + r % 208, 48 + g % 208, 48 + b % 208)
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Style {
    mode: Mode,
    aura: bool,
    selected: Option<u32>,
}
pub struct View {
    large: Option<canvas::Canvas>,
    navigator: crate::navigator::Navigator,
    preview: Option<egui::TextureHandle>,
    data: Raster,
    mode: Mode,
    aura: bool,
    selected: Option<u32>,
    tiles: HashMap<(u32, u32), egui::TextureHandle>,
    classes: Vec<u32>,
}
impl View {
    pub fn new(data: Raster) -> Self {
        Self {
            large: None,
            navigator: Default::default(),
            preview: None,
            aura: data.original.as_ref().is_none_or(|p| p.samples.is_none()),
            data,
            mode: Mode::Original,
            selected: None,
            tiles: HashMap::new(),
            classes: vec![],
        }
    }
    pub fn size(&self) -> [f64; 2] {
        [self.data.size.0.into(), self.data.size.1.into()]
    }
    pub fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        camera: &mut Camera,
        l: Language,
        palette: crate::theme::Palette,
    ) {
        ui.heading(format!("{:?}", self.data.format));
        for (zh, en, value) in &self.data.metadata.0 {
            crate::theme::kv_row(ui, palette, l.text(zh, en), value.get(l));
        }
        if self.data.format == ImageFormat::Png
            && (self.data.original.is_some()
                || self.data.detail.is_some()
                || self.mode != Mode::Original)
        {
            self.mask_controls(ui, l);
        }
        let size = self.size();
        if self.navigator.image_is_clipped(size) {
            crate::theme::section_divider(ui, palette);
            crate::theme::section_title(ui, palette, l.text("全景导航", "Image navigator"));
            if self.preview.is_none()
                && self.data.original.is_some()
                && (self.large.is_none() || self.mode != Mode::Original)
            {
                self.preview = Some(ui.ctx().load_texture(
                    "raster overview",
                    self.overview_pixels(),
                    self.texture_options(),
                ));
            }
            self.navigator.show(
                ui,
                camera,
                size,
                self.preview
                    .as_ref()
                    .or_else(|| self.large.as_ref().map(|c| &c.texture)),
                l,
                palette,
            );
            let zoom = camera.pixel_scale() * f64::from(ui.ctx().pixels_per_point()) * 100.;
            crate::theme::kv_row(
                ui,
                palette,
                l.text("缩放比例", "Zoom"),
                format!("{zoom:.1}%"),
            );
        }
        if self.mode == Mode::Class {
            self.legend(ui, l);
        }
    }

    fn mask_controls(&mut self, ui: &mut egui::Ui, l: Language) {
        ui.separator();
        ui.label(l.text("显示为", "Display as"));
        let old = (self.mode, self.aura);
        for (mode, zh, en) in [
            (Mode::Original, "原图", "Original"),
            (Mode::Binary, "二值 mask", "Binary mask"),
            (Mode::Class, "类别 mask", "Class mask"),
            (Mode::Instance, "实例 mask", "Instance mask"),
        ] {
            ui.radio_value(&mut self.mode, mode, l.text(zh, en));
        }
        if self.mode == Mode::Instance
            && let Some(pixels) = &self.data.original
        {
            if pixels.samples.is_none() {
                ui.checkbox(
                    &mut self.aura,
                    format!("Aura RGB (RG = ID, B = {})", l.text("类别", "class")),
                );
            } else {
                ui.label(l.text("单通道 ID", "Single-channel ID"));
            }
            ui.label(l.text(
                "点击实例高亮，再次点击取消",
                "Click an instance to toggle highlight",
            ));
        }
        if old != (self.mode, self.aura) {
            self.invalidate_colors();
            self.selected = None;
        }
        if self.large.is_none()
            && self.mode == Mode::Class
            && self.classes.is_empty()
            && let Some(pixels) = &self.data.original
        {
            self.classes = pixels.class_ids(|| false);
        }
    }
    fn legend(&self, ui: &mut egui::Ui, l: Language) {
        for id in self.classes.iter().take(256) {
            ui.horizontal(|ui| {
                ui.colored_label(color(*id), "■");
                ui.label(id.to_string());
            });
        }
        if self.classes.len() > 256 {
            ui.label(l.text("仅显示 256 个类别", "Showing 256 classes"));
        }
    }
    fn invalidate_colors(&mut self) {
        self.tiles.clear();
        if let Some(large) = &mut self.large {
            large.invalidate();
        }
        self.preview = None;
    }

    fn texture_options(&self) -> egui::TextureOptions {
        if self.mode == Mode::Original {
            egui::TextureOptions::LINEAR
        } else {
            egui::TextureOptions::NEAREST
        }
    }

    fn overview_pixels(&self) -> egui::ColorImage {
        let (w, h) = self.data.size;
        let scale = (512.0 / f64::from(w.max(h))).min(1.0);
        let width = (f64::from(w) * scale).round().max(1.0) as u32;
        let height = (f64::from(h) * scale).round().max(1.0) as u32;
        // Sample source pixel centers before applying the same palette as the canvas.
        let sample = |i: u32, src: u32, dst: u32| {
            ((u64::from(2 * i + 1) * u64::from(src)) / (2 * u64::from(dst))) as u32
        };
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            let sy = sample(y, h, height);
            for x in 0..width {
                pixels.push(self.pixel(sample(x, w, width), sy));
            }
        }
        egui::ColorImage::new([width as usize, height as usize], pixels)
    }

    fn aura(&self) -> bool {
        self.mode == Mode::Instance && self.aura
    }
    fn style(&self) -> Style {
        Style {
            mode: self.mode,
            aura: self.aura,
            selected: self.selected,
        }
    }
    fn pixel(&self, x: u32, y: u32) -> Color32 {
        self.data
            .original
            .as_ref()
            .unwrap()
            .pixel(x, y, self.style())
    }
    pub fn start(ctx: &egui::Context, strip: &Strip, budget: Budget) -> Self {
        let mut view = Self::new(Raster {
            format: strip.format,
            size: strip.size,
            metadata: Metadata::default(),
            original: None,
            bands: None,
            detail: None,
        });
        view.large = Some(canvas::Canvas::new(ctx, strip, budget));
        view
    }
    pub fn receive(&mut self, strip: Strip) {
        if let Some(canvas) = &mut self.large {
            canvas.receive(strip);
        }
    }
    pub fn finish(&mut self, image: Raster) {
        if let Some(canvas) = &mut self.large {
            canvas.finish_loading();
        }
        if image.original.as_ref().is_some_and(|p| p.samples.is_some()) {
            self.aura = false;
        }
        self.data = image;
    }
    pub fn tiles(&mut self, ctx: &egui::Context, batch: TileBatch) {
        let style = self.style();
        if let Some(canvas) = &mut self.large
            && let Some(ids) = canvas.install(ctx, batch, style)
        {
            self.classes = ids;
        }
    }
    pub fn preview_only(&self) -> bool {
        self.data.original.is_none() && self.data.bands.is_none() && self.data.detail.is_none()
    }
    pub fn detail_failed(&mut self, error: anyhow::Error) {
        // The overview is still usable. Never substitute its colors for source samples.
        if let Some(canvas) = &mut self.large {
            canvas.finish_loading();
        }
        self.data.detail = None;
        self.data.bands = None;
        self.data.original = None;
        self.mode = Mode::Original;
        self.selected = None;
        self.data
            .metadata
            .add("原图读取失败", "Detail unavailable", error);
        self.invalidate_colors();
    }
    pub fn draw(
        &mut self,
        p: &egui::Painter,
        response: &egui::Response,
        camera: &Camera,
        rect: Rect,
        l: Language,
    ) -> Option<crate::source::Plan> {
        let (w, h) = self.data.size;
        if self.navigator.update(camera.visible(rect)) {
            p.ctx().request_repaint();
        }
        let point = response.hover_pos().and_then(|pos| {
            let [x, y] = camera.unproject(rect, pos);
            ((0.0..f64::from(w)).contains(&x) && (0.0..f64::from(h)).contains(&y))
                .then_some((x as u32, y as u32))
        });
        if let (Some((x, y)), Some(pixels)) = (point, &self.data.original) {
            let id = pixels.id(x, y, self.aura());
            let value = if self.mode == Mode::Original && pixels.samples.is_none() {
                format!("RGBA {:?}", pixels.display.get_pixel(x, y).0)
            } else if self.aura() {
                format!(
                    "ID {id} · {} {}",
                    l.text("类别", "class"),
                    pixels.display.get_pixel(x, y)[2]
                )
            } else {
                format!("{} {id}", l.text("值", "Value"))
            };
            response
                .clone()
                .on_hover_text_at_pointer(format!("({x}, {y}) · {value}"));
            if response.clicked() && self.mode == Mode::Instance {
                self.selected = (id != 0 && self.selected != Some(id)).then_some(id);
                self.invalidate_colors();
                p.ctx().request_repaint();
            }
        } else if let Some((x, y)) = point
            && let Some(rgba) = self.large.as_ref().and_then(|canvas| canvas.sample((x, y)))
        {
            response
                .clone()
                .on_hover_text_at_pointer(format!("({x}, {y}) · RGBA {rgba:?}"));
        }
        let style = self.style();
        if self.large.is_some()
            && self.mode != Mode::Original
            && self.data.original.is_some()
            && self.preview.is_none()
        {
            self.preview = Some(p.ctx().load_texture(
                "mask overview",
                self.overview_pixels(),
                egui::TextureOptions::NEAREST,
            ));
        }
        if let Some(large) = &mut self.large {
            return large.draw(
                p,
                rect,
                camera,
                &self.data,
                style,
                self.preview.as_ref(),
                point,
            );
        }
        const TILE: u32 = 512;
        for y in (0..h).step_by(TILE as usize) {
            for x in (0..w).step_by(TILE as usize) {
                let (tw, th) = (TILE.min(w - x), TILE.min(h - y));
                let bounds =
                    camera.project(rect, [x.into(), y.into(), (x + tw).into(), (y + th).into()]);
                if !bounds.intersects(rect) {
                    continue;
                }
                if !self.tiles.contains_key(&(x, y)) {
                    let mut pixels = Vec::with_capacity((tw * th) as usize);
                    for j in y..y + th {
                        for i in x..x + tw {
                            pixels.push(self.pixel(i, j));
                        }
                    }
                    let tex = p.ctx().load_texture(
                        "raster tile",
                        egui::ColorImage::new([tw as usize, th as usize], pixels),
                        self.texture_options(),
                    );
                    self.tiles.insert((x, y), tex);
                }
                paint_texture(p, &self.tiles[&(x, y)], bounds);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_sidebar_shows_overview_only_while_image_is_clipped() {
        for format in [ImageFormat::Jpeg, ImageFormat::Png, ImageFormat::WebP] {
            let ctx = egui::Context::default();
            let mut view = View::new(Raster {
                format,
                metadata: Metadata::default(),
                size: (800, 400),
                detail: None,
                bands: None,
                original: Some(Arc::new(Pixels {
                    display: image::RgbaImage::new(800, 400).into(),
                    samples: None,
                })),
            });
            let mut camera = Camera::default();
            let mut draw = |visible| {
                view.navigator.update(visible);
                let output = ctx.run(Default::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        view.sidebar(
                            ui,
                            &mut camera,
                            Language::English,
                            crate::theme::NIGHT_PALETTE,
                        )
                    });
                });
                output.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(t) if t.galley.text()=="Image navigator"))
            };
            assert!(!draw([-100., -100., 900., 500.]));
            assert!(draw([10., -100., 1010., 500.])); // panned, even though viewport is larger
            assert!(draw([200., 100., 600., 300.])); // zoomed in
            assert!(!draw([0., 0., 800., 400.]));
        }
    }

    #[test]
    fn switching_modes_preserves_ids_and_highlights_only_the_selected_instance() {
        let mut view = View::new(Raster {
            size: (4, 1),
            bands: None,
            detail: None,
            format: ImageFormat::Png,
            metadata: Metadata::default(),
            original: Some(Arc::new(Pixels {
                display: image::RgbaImage::from_pixel(4, 1, image::Rgba([1, 2, 3, 128])).into(),
                samples: Some(vec![0, 1, 256, 65535]),
            })),
        });
        assert_eq!(
            view.pixel(1, 0),
            Color32::from_rgba_unmultiplied(1, 2, 3, 128)
        );
        view.mode = Mode::Binary;
        assert_ne!(view.pixel(0, 0), view.pixel(1, 0));
        assert_eq!(view.pixel(1, 0), view.pixel(3, 0));
        view.mode = Mode::Class;
        assert_ne!(view.pixel(1, 0), view.pixel(2, 0));
        view.mode = Mode::Instance;
        view.selected = Some(65535);
        assert_eq!(view.pixel(3, 0), Color32::YELLOW);
        assert_eq!(view.pixel(2, 0), color(256));
        assert_eq!(view.data.original.as_ref().unwrap().id(3, 0, false), 65535);
        for mode in [Mode::Original, Mode::Binary, Mode::Class, Mode::Instance] {
            view.mode = mode;
            let preview = view.overview_pixels();
            assert_eq!(preview.size, [4, 1]);
            assert_eq!(
                preview.pixels,
                (0..4).map(|x| view.pixel(x, 0)).collect::<Vec<_>>()
            );
        }
    }
}
