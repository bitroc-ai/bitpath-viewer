mod metadata;
use crate::{
    i18n::{Language, Text},
    render::{Camera, paint_texture},
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Color32, Rect};
use image::{ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use metadata::Metadata;
use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    io::BufReader,
    path::Path,
};

pub struct Raster {
    format: ImageFormat,
    display: RgbaImage,
    metadata: Metadata,
    // Exact PNG samples for grayscale and indexed images, including packed depths.
    samples: Option<Vec<u16>>,
}
pub fn open(path: &Path) -> Result<Option<Raster>> {
    let file = File::open(path)?;
    let file_size = file.metadata()?.len();
    let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
    let Some(format @ (ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)) = reader.format()
    else {
        return Ok(None);
    };
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        u64::from(w) * u64::from(h) <= 16_777_216,
        Text::pair(
            "图片超过 16777216 像素上限",
            "Image exceeds the 16777216 pixel limit"
        )
    );
    let mut metadata = Metadata::default();
    metadata.add(
        "文件名",
        "File name",
        path.file_name().unwrap_or_default().to_string_lossy(),
    );
    metadata.add("文件大小", "File size", format!("{file_size} B"));
    metadata.add("原始尺寸", "Stored dimensions", format!("{w} × {h} px"));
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
    }
    if let Ok(Some(bytes)) = decoder.exif_metadata() {
        metadata.exif(bytes);
    }
    if let Ok(Some(profile)) = decoder.icc_profile() {
        metadata.add("ICC 配置", "ICC profile", format!("{} B", profile.len()));
    }
    let orientation = decoder.orientation()?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    if format == ImageFormat::Jpeg {
        image.apply_orientation(orientation);
    }
    let samples = if format == ImageFormat::Png {
        read_samples(path, (w, h), &mut metadata)?
    } else {
        None
    };
    if let Some(values) = &samples {
        let mut seen = vec![false; 1 << 16];
        for &v in values {
            seen[v as usize] = true;
        }
        if let (Some(low), Some(high)) = (
            seen.iter().position(|&used| used),
            seen.iter().rposition(|&used| used),
        ) {
            metadata.add("原始值范围", "Sample range", format!("{low} – {high}"));
            metadata.add(
                "不同值数量",
                "Distinct values",
                seen.iter().filter(|&&used| used).count(),
            );
        }
    }
    if (image.width(), image.height()) != (w, h) {
        metadata.add(
            "显示尺寸",
            "Display dimensions",
            format!("{} × {} px", image.width(), image.height()),
        );
    }
    Ok(Some(Raster {
        metadata,
        format,
        display: image.into_rgba8(),
        samples,
    }))
}
fn read_samples(
    path: &Path,
    dimensions: (u32, u32),
    metadata: &mut Metadata,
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
    metadata.png(reader.info());
    if !matches!(
        reader.info().color_type,
        png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha | png::ColorType::Indexed
    ) {
        return Ok(None);
    }
    let mut bytes = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| anyhow::anyhow!("PNG buffer overflow"))?
    ];
    let info = reader.next_frame(&mut bytes)?;
    let depth = info.bit_depth as usize;
    let stride = info.color_type.samples();
    let mut values = Vec::with_capacity(info.width as usize * info.height as usize);
    for row in bytes[..info.buffer_size()].chunks_exact(info.line_size) {
        for x in 0..info.width as usize {
            let offset = x * stride;
            values.push(match depth {
                16 => u16::from_be_bytes([row[offset * 2], row[offset * 2 + 1]]),
                8 => row[offset] as u16,
                _ => {
                    ((row[offset * depth / 8] >> (8 - depth - offset * depth % 8))
                        & ((1 << depth) - 1)) as u16
                }
            });
        }
    }
    Ok(Some(values))
}
impl Raster {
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
    pub fn inspect(&self) -> String {
        let (w, h) = self.display.dimensions();
        let (x, y) = (w / 2, h / 2);
        let mut summary = format!(
            "{:?} · {w} × {h} · center ({x}, {y}) RGBA {:?}",
            self.format,
            self.display.get_pixel(x, y).0
        );
        if self.samples.is_some() {
            summary.push_str(&format!(" · value {}", self.id(x, y, false)));
        } else if self.format == ImageFormat::Png {
            summary.push_str(&format!(
                " · Aura ID {} class {}",
                self.id(x, y, true),
                self.display.get_pixel(x, y)[2]
            ));
        }
        for (_, key, value) in &self.metadata.0 {
            summary.push_str(&format!("\n{key}: {}", value.get(Language::English)));
        }
        summary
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
pub struct View {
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
            navigator: Default::default(),
            preview: None,
            aura: data.samples.is_none(),
            data,
            mode: Mode::Original,
            selected: None,
            tiles: HashMap::new(),
            classes: vec![],
        }
    }
    pub fn size(&self) -> [f64; 2] {
        [
            self.data.display.width().into(),
            self.data.display.height().into(),
        ]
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
        if self.data.format == ImageFormat::Png {
            self.mask_controls(ui, l);
        }
        let size = self.size();
        if self.navigator.image_is_clipped(size) {
            crate::theme::section_divider(ui, palette);
            crate::theme::section_title(ui, palette, l.text("全景导航", "Image navigator"));
            if self.preview.is_none() {
                self.preview = Some(ui.ctx().load_texture(
                    "raster overview",
                    self.overview_pixels(),
                    self.texture_options(),
                ));
            }
            self.navigator
                .show(ui, camera, size, self.preview.as_ref(), l, palette);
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
        let (w, h) = self.data.display.dimensions();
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
        if self.mode == Mode::Instance {
            if self.data.samples.is_none() {
                ui.checkbox(&mut self.aura, "Aura RGB (RG = ID, B = class)");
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
            if self.mode == Mode::Class && self.classes.is_empty() {
                let mut ids = BTreeSet::new();
                for y in 0..h {
                    for x in 0..w {
                        ids.insert(self.data.id(x, y, false));
                        if ids.len() > 256 {
                            break;
                        }
                    }
                    if ids.len() > 256 {
                        break;
                    }
                }
                self.classes = ids.into_iter().collect();
            }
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
        let (w, h) = self.data.display.dimensions();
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
    fn pixel(&self, x: u32, y: u32) -> Color32 {
        let id = self.data.id(x, y, self.aura());
        match self.mode {
            Mode::Original => {
                let [r, g, b, a] = self.data.display.get_pixel(x, y).0;
                Color32::from_rgba_unmultiplied(r, g, b, a)
            }
            Mode::Binary if id != 0 => Color32::from_rgb(64, 220, 160),
            Mode::Instance if self.selected == Some(id) => Color32::YELLOW,
            _ => color(id),
        }
    }
    pub fn draw(
        &mut self,
        p: &egui::Painter,
        response: &egui::Response,
        camera: &Camera,
        rect: Rect,
        l: Language,
    ) {
        let (w, h) = self.data.display.dimensions();
        if self.navigator.update(camera.visible(rect)) {
            p.ctx().request_repaint();
        }
        let area = camera.project(rect, [0., 0., w.into(), h.into()]);
        if let Some(pos) = response.hover_pos().filter(|p| area.contains(*p)) {
            let x = (((pos.x - area.left()) / area.width() * w as f32) as u32).min(w - 1);
            let y = (((pos.y - area.top()) / area.height() * h as f32) as u32).min(h - 1);
            let id = self.data.id(x, y, self.aura());
            let value = if self.mode == Mode::Original && self.data.samples.is_none() {
                format!("RGBA {:?}", self.data.display.get_pixel(x, y).0)
            } else if self.aura() {
                format!(
                    "ID {id} · {} {}",
                    l.text("类别", "class"),
                    self.data.display.get_pixel(x, y)[2]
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
                display: RgbaImage::new(800, 400),
                samples: None,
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
            display: RgbaImage::from_pixel(4, 1, image::Rgba([1, 2, 3, 128])),
            format: ImageFormat::Png,
            metadata: Metadata::default(),
            samples: Some(vec![0, 1, 256, 65535]),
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
        assert_eq!(view.data.id(3, 0, false), 65535);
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
