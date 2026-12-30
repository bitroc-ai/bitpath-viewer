//! A resolution-independent preview plus a bounded working set of detail tiles.
use super::{Budget, Mode, Pixels, Raster, Strip, Style, bands::Bands};
use crate::{
    render::{Camera, paint_texture},
    source::Plan,
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureOptions, pos2};
use image::GenericImageView;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

const SIDE: u32 = 512;
fn detail_step(scale: f64) -> u32 {
    if scale <= 0.25 {
        4
    } else if scale <= 0.5 {
        2
    } else {
        1
    }
}
// Source origin and the number of source pixels per texture pixel.
type Tile = (u32, u32, u32);

type Point = (u32, u32);
type Sample = (Point, [u8; 4]);

enum Source {
    Memory(Arc<Pixels>),
    Bands(Arc<Bands>),
}

pub struct TileRequest {
    source: Source,
    sample: Option<Point>,
    style: Style,
    tiles: Vec<Tile>,
    scan_classes: bool,
}
pub struct TileBatch {
    sample: Option<Sample>,
    style: Style,
    items: Vec<(Tile, ColorImage)>,
    classes: Option<Vec<u32>>,
}
impl TileRequest {
    pub fn prepare(self, cancelled: impl Fn() -> bool) -> Result<TileBatch> {
        let mut items = Vec::new();
        let mut sample = None;
        let size = match &self.source {
            Source::Memory(original) => original.display.dimensions(),
            Source::Bands(bands) => {
                if let Some((x, y)) = self.sample {
                    let pixel = bands.read_rect(x, y, 1, 1, &cancelled)?.get_pixel(0, 0).0;
                    sample = Some(((x, y), pixel));
                }
                bands.size()
            }
        };
        for (x, y, step) in self.tiles {
            let (w, h) = ((SIDE * step).min(size.0 - x), (SIDE * step).min(size.1 - y));
            // Only one source rectangle is resident at a time, even when a
            // batch contains several downsampled tiles.
            let region;
            let (pixels, x0, y0) = match &self.source {
                Source::Memory(original) => (original.as_ref(), x, y),
                Source::Bands(bands) => {
                    region = Pixels {
                        display: bands.read_rect(x, y, w, h, &cancelled)?,
                        samples: None,
                    };
                    (&region, 0, 0)
                }
            };
            let dims = [w.div_ceil(step) as usize, h.div_ceil(step) as usize];
            let mut colors = Vec::with_capacity(dims[0] * dims[1]);
            for j in (y0..y0 + h).step_by(step as usize) {
                if (j - y0) % 32 == 0 {
                    ensure!(!cancelled(), "Cancelled");
                }
                for i in (x0..x0 + w).step_by(step as usize) {
                    if step == 1 || self.style.mode != Mode::Original {
                        colors.push(pixels.pixel(i, j, self.style));
                    } else {
                        // Average premultiplied samples so transparent pixels
                        // cannot leak hidden RGB into the smaller texture.
                        let mut sum = [0u32; 4];
                        let mut n = 0;
                        for sy in j..(j + step).min(y0 + h) {
                            for sx in i..(i + step).min(x0 + w) {
                                let pixel = pixels.pixel(sx, sy, self.style).to_array();
                                for c in 0..4 {
                                    sum[c] += u32::from(pixel[c]);
                                }
                                n += 1;
                            }
                        }
                        let [r, g, b, a] = sum.map(|v| ((v + n / 2) / n) as u8);
                        colors.push(Color32::from_rgba_premultiplied(r, g, b, a));
                    }
                }
            }
            items.push(((x, y, step), ColorImage::new(dims, colors)));
        }
        let classes = match self.source {
            Source::Memory(original) if self.scan_classes => Some(original.class_ids(cancelled)),
            _ => None,
        };
        Ok(TileBatch {
            sample,
            style: self.style,
            items,
            classes,
        })
    }
}

pub(super) struct Canvas {
    pub texture: TextureHandle,
    budget: Budget,
    pending: bool,
    inspected: Option<Sample>,
    classes_ready: bool,
    tiles: HashMap<Tile, (TextureHandle, u64)>,
    clock: u64,
    hover_since: Option<Instant>,
}
impl Canvas {
    pub fn new(ctx: &egui::Context, first: &Strip, budget: Budget) -> Self {
        let (w, h) = first.target;
        let image = if first.pixels.size[1] == h as usize {
            first.pixels.clone()
        } else {
            Arc::new(ColorImage::filled(
                [w as usize, h as usize],
                Color32::TRANSPARENT,
            ))
        };
        let texture = ctx.load_texture("raster preview", image, TextureOptions::LINEAR);
        Self {
            texture,
            budget,
            pending: false,
            inspected: None,
            classes_ready: false,
            tiles: HashMap::new(),
            clock: 0,
            hover_since: None,
        }
    }
    pub fn receive(&mut self, strip: Strip) {
        if strip.pixels.size != self.texture.size() {
            self.texture
                .set_partial([0, strip.y as usize], strip.pixels, TextureOptions::LINEAR);
        }
    }
    pub fn sample(&self, point: Point) -> Option<[u8; 4]> {
        self.inspected
            .filter(|(p, _)| *p == point)
            .map(|(_, rgba)| rgba)
    }
    pub fn invalidate(&mut self) {
        self.inspected = None;
        self.tiles.clear();
    }

    pub fn finish_loading(&mut self) {
        self.pending = false;
    }

    pub fn install(
        &mut self,
        ctx: &egui::Context,
        batch: TileBatch,
        style: Style,
    ) -> Option<Vec<u32>> {
        self.pending = false;
        if batch.style != style {
            return None;
        }
        if batch.sample.is_some() {
            self.inspected = batch.sample;
        }
        let options = if style.mode == Mode::Original {
            TextureOptions::LINEAR
        } else {
            TextureOptions::NEAREST
        };
        for (key, image) in batch.items {
            while self.tiles.len() >= self.budget.tile_count() {
                let oldest = *self
                    .tiles
                    .iter()
                    .min_by_key(|(_, (_, time))| time)
                    .unwrap()
                    .0;
                self.tiles.remove(&oldest);
            }
            self.tiles.insert(
                key,
                (
                    ctx.load_texture("raster detail", image, options),
                    self.clock,
                ),
            );
        }
        self.classes_ready |= batch.classes.is_some();
        batch.classes
    }
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        p: &egui::Painter,
        rect: Rect,
        camera: &Camera,
        data: &Raster,
        style: Style,
        mask: Option<&TextureHandle>,
        hover: Option<Point>,
    ) -> Option<Plan> {
        let (w, h) = data.size;
        let area = camera.project(rect, [0., 0., w.into(), h.into()]);
        let texture = mask.unwrap_or(&self.texture);
        let scale = camera.pixel_scale() * f64::from(p.ctx().pixels_per_point());
        let preview_scale = texture.size().into_iter().max().unwrap() as f64 / f64::from(w.max(h));
        let overview = camera.auto_fit;
        let zoomed = !(overview && self.budget.low)
            && scale > preview_scale * (if overview { 1.15 } else { 1.02 });
        let want_tiles = zoomed || style.mode != Mode::Original;
        if data.original.is_none() && data.bands.is_none() {
            paint_texture(p, texture, area);
            // Don't start another decode just because the cursor was sitting
            // over the window when a file was opened.
            let ctx = p.ctx();
            if hover.is_none() {
                self.hover_since = None;
            } else if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                self.hover_since = Some(Instant::now());
                ctx.request_repaint_after(Duration::from_millis(400));
            }
            let inspect = self
                .hover_since
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(380));
            // Keep the key until the worker replies, so the UI still knows that
            // exact samples and mask controls are available during the decode.
            if !self.pending
                && (want_tiles || inspect)
                && let Some(key) = &data.detail
            {
                self.pending = true;
                return Some(Plan::RasterDetail(key.clone()));
            }
            return None;
        }
        let sample = hover.filter(|&point| data.bands.is_some() && self.sample(point).is_none());
        if !want_tiles || !area.intersects(rect) {
            paint_texture(p, texture, area);
            return self.request(data, style, vec![], sample);
        }

        self.clock += 1;
        let [l, t, r, b] = camera.visible(rect);
        // At intermediate zoom use a smaller detail level to cover the
        // viewport within budget. Actual Size always uses exact source pixels.
        let step = detail_step(scale);
        let span = SIDE * step;
        let start = |v: f64| (v.max(0.) as u32 / span) * span;
        let mut visible = Vec::new();
        for y in (start(t)..(b.ceil() as u32).min(h)).step_by(span as usize) {
            for x in (start(l)..(r.ceil() as u32).min(w)).step_by(span as usize) {
                visible.push((x, y));
            }
        }
        // Keep the most useful tiles resident even if the zoom level exposes
        // more source pixels than the entire texture budget.
        let (src_x, src_y) = hover
            .map(|(x, y)| (x as f32, y as f32))
            .unwrap_or((((l + r) * 0.5) as f32, ((t + b) * 0.5) as f32));
        visible.sort_unstable_by_key(|&(x, y)| {
            let dx = x as f32 + span as f32 / 2. - src_x;
            let dy = y as f32 + span as f32 / 2. - src_y;
            (dx * dx + dy * dy) as u64
        });
        let mut missing = Vec::new();
        for (i, &(x, y)) in visible.iter().enumerate() {
            let x1 = (x + span).min(w);
            let y1 = (y + span).min(h);
            let dst = camera.project(rect, [x.into(), y.into(), x1.into(), y1.into()]);
            let priority = i < self.budget.tile_count();
            if let Some((tile, used)) = self.tiles.get_mut(&(x, y, step)) {
                if priority {
                    *used = self.clock;
                }
                paint_texture(p, tile, dst);
            } else {
                // Use disjoint regions, so transparent detail never blends with
                // its own lower-resolution preview underneath.
                let uv = |i, j| pos2(i as f32 / w as f32, j as f32 / h as f32);
                p.image(
                    texture.id(),
                    dst,
                    Rect::from_min_max(uv(x, y), uv(x1, y1)),
                    Color32::WHITE,
                );
                if priority {
                    missing.push((x, y, step));
                }
            }
        }
        // Only read ahead once the visible set is sharp. Keep the preceding
        // and following rows inside the same LRU budget as visible textures.
        let spare = self.budget.tile_count().saturating_sub(visible.len());
        if data.bands.is_some() && missing.is_empty() && !self.pending {
            let above = start(t).checked_sub(span);
            let below = b.ceil().min(h.into()) as u32;
            let below = below.div_ceil(span) * span;
            let neighbors = [Some(below).filter(|&y| y < h), above]
                .into_iter()
                .flatten()
                .flat_map(|y| {
                    (start(l)..(r.ceil() as u32).min(w))
                        .step_by(span as usize)
                        .map(move |x| (x, y, step))
                });
            for key in neighbors.take(spare) {
                if let Some((_, used)) = self.tiles.get_mut(&key) {
                    *used = self.clock;
                } else {
                    missing.push(key);
                }
            }
        }
        missing.truncate(if self.budget.low || step > 1 { 2 } else { 4 });
        self.request(data, style, missing, sample)
    }

    fn request(
        &mut self,
        data: &Raster,
        style: Style,
        tiles: Vec<Tile>,
        sample: Option<Point>,
    ) -> Option<Plan> {
        if self.pending || (tiles.is_empty() && sample.is_none()) {
            return None;
        }
        let source = if let Some(bands) = &data.bands {
            Source::Bands(bands.clone())
        } else {
            Source::Memory(data.original.as_ref()?.clone())
        };
        self.pending = true;
        Some(Plan::RasterTiles(TileRequest {
            source,
            sample,
            style,
            tiles,
            scan_classes: style.mode == Mode::Class && !self.classes_ready,
        }))
    }
}

#[cfg(test)]
mod tests;
