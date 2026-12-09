use crate::i18n::Text;
use crate::{
    dicom::{GrayFrame, Window},
    wsi::{self, Info, Tile},
};
use eframe::{
    egui::{self, Color32, Pos2, Rect, Vec2, pos2, vec2},
    egui_wgpu, wgpu,
};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use wgpu::util::DeviceExt;

const TILE_TEXTURE_BUDGET: usize = 128 * 1024 * 1024;
const MAX_VIEW_TILES: usize = 96;

pub struct Camera {
    center: [f64; 2],
    scale: f64,
    pub auto_fit: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            center: [0.0; 2],
            scale: 1.0,
            auto_fit: true,
        }
    }
}

impl Camera {
    pub fn fit(&mut self, rect: Rect, size: [f64; 2]) {
        self.center = [size[0] * 0.5, size[1] * 0.5];
        self.scale = (f64::from(rect.width()) / size[0])
            .min(f64::from(rect.height()) / size[1])
            .max(1e-9)
            * 0.96;
        self.auto_fit = true;
    }

    pub fn actual_size(&mut self, pixels_per_point: f32, rect: Rect, size: [f64; 2]) {
        self.scale = 1.0 / f64::from(pixels_per_point);
        self.clamp(size, rect);
        self.auto_fit = false;
    }

    pub fn pixel_scale(&self) -> f64 {
        self.scale
    }

    pub fn translate(&mut self, delta: Vec2, size: [f64; 2], rect: Rect) {
        self.center[0] -= f64::from(delta.x) / self.scale;
        self.center[1] -= f64::from(delta.y) / self.scale;
        self.clamp(size, rect);
        self.auto_fit = false;
    }

    pub fn zoom(&mut self, factor: f64, anchor: Pos2, rect: Rect, size: [f64; 2]) {
        let offset = anchor - rect.center();
        let old = self.scale;
        let minimum =
            (f64::from(rect.width()) / size[0]).min(f64::from(rect.height()) / size[1]) * 0.20;
        self.scale = (self.scale * factor).clamp(minimum.max(1e-9), 48.0_f64.max(minimum));
        let diff = 1.0 / old - 1.0 / self.scale;
        self.center[0] += f64::from(offset.x) * diff;
        self.center[1] += f64::from(offset.y) * diff;
        self.clamp(size, rect);
        self.auto_fit = false;
    }

    fn clamp(&mut self, size: [f64; 2], rect: Rect) {
        for (i, viewport) in [rect.width(), rect.height()].into_iter().enumerate() {
            let allowance = f64::from(viewport) * 0.30 / self.scale;
            self.center[i] = self.center[i].clamp(-allowance, size[i] + allowance);
        }
    }

    pub fn project(&self, rect: Rect, image: [f64; 4]) -> Rect {
        let center = rect.center();
        let point = |x: f64, y: f64| {
            center
                + vec2(
                    ((x - self.center[0]) * self.scale) as f32,
                    ((y - self.center[1]) * self.scale) as f32,
                )
        };
        Rect::from_min_max(point(image[0], image[1]), point(image[2], image[3]))
    }

    pub fn center_on(&mut self, point: [f64; 2], size: [f64; 2]) {
        self.center = [point[0].clamp(0., size[0]), point[1].clamp(0., size[1])];
        self.auto_fit = false;
    }

    /// Image coordinates under a screen position.
    pub fn unproject(&self, rect: Rect, pos: Pos2) -> [f64; 2] {
        let offset = pos - rect.center();
        [
            self.center[0] + f64::from(offset.x) / self.scale,
            self.center[1] + f64::from(offset.y) / self.scale,
        ]
    }

    pub fn visible(&self, rect: Rect) -> [f64; 4] {
        let w = f64::from(rect.width()) * 0.5 / self.scale;
        let h = f64::from(rect.height()) * 0.5 / self.scale;
        [
            self.center[0] - w,
            self.center[1] - h,
            self.center[0] + w,
            self.center[1] + h,
        ]
    }
}

#[derive(Default)]
pub struct SlideCanvas {
    pub displayed_level: Option<usize>,
    textures: HashMap<Tile, CachedTexture>,
    failed: HashSet<Tile>,
    pub preview: Option<egui::TextureHandle>,
    bytes: usize,
    clock: u64,
}

struct CachedTexture {
    texture: egui::TextureHandle,
    bytes: usize,
    used_at: u64,
}

pub fn texture(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let [w, h] = [img.width() as usize, img.height() as usize];
    ctx.load_texture(
        name,
        egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw()),
        egui::TextureOptions::LINEAR,
    )
}

pub fn paint_texture(painter: &egui::Painter, image: &egui::TextureHandle, rect: Rect) {
    painter.image(
        image.id(),
        rect,
        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

impl SlideCanvas {
    pub fn insert(&mut self, ctx: &egui::Context, key: Tile, image: &RgbaImage) {
        if self.textures.contains_key(&key) {
            return;
        }
        let bytes = image.as_raw().len();
        while self.bytes + bytes > TILE_TEXTURE_BUDGET {
            let Some(oldest) = self
                .textures
                .iter()
                .min_by_key(|(_, tile)| tile.used_at)
                .map(|(t, _)| *t)
            else {
                break;
            };
            self.bytes -= self.textures.remove(&oldest).unwrap().bytes;
        }
        self.textures.insert(
            key,
            CachedTexture {
                texture: texture(ctx, "wsi tile", image),
                bytes,
                used_at: self.clock,
            },
        );
        self.bytes += bytes;
    }

    pub fn missing(&self, tile: &Tile) -> bool {
        !self.textures.contains_key(tile) && !self.failed.contains(tile)
    }

    pub fn fail(&mut self, tile: Tile) {
        if self.failed.len() >= 1024 {
            self.failed.clear();
        }
        self.failed.insert(tile);
    }

    pub fn draw(
        &mut self,
        painter: &egui::Painter,
        camera: &Camera,
        rect: Rect,
        info: &Info,
        scale_factor: f32,
    ) -> Vec<Tile> {
        self.clock += 1;
        let base = info.levels[0];
        let area = camera.project(rect, [0.0, 0.0, base.width.into(), base.height.into()]);
        let painter = painter.with_clip_rect(rect.intersect(area));
        if area.intersects(rect) {
            painter.rect_filled(area, 0.0, Color32::from_gray(240));
        }
        if let Some(preview) = &self.preview {
            paint_texture(&painter, preview, area);
        }
        let desired = 1.0 / (camera.scale * f64::from(scale_factor));
        let mut level = info
            .levels
            .iter()
            .rposition(|l| l.downsample[0].max(l.downsample[1]) <= desired * 1.3)
            .unwrap_or(0);
        let visible = camera.visible(rect);
        while level + 1 < info.levels.len()
            && visible_tiles(visible, info.levels[level]).is_some_and(|[x0, y0, x1, y1]| {
                (u64::from(x1 - x0) + 1) * (u64::from(y1 - y0) + 1) > MAX_VIEW_TILES as u64
            })
        {
            level += 1;
        }
        let mut drawn: Vec<_> = self
            .textures
            .iter_mut()
            .filter_map(|(key, item)| {
                if key.level < level {
                    return None;
                }
                let l = info.levels[key.level];
                let [x, y, w, h] = key.bounds(l);
                let [dx, dy] = l.downsample;
                let bounds = [
                    f64::from(x) * dx,
                    f64::from(y) * dy,
                    if x + w == l.width {
                        f64::from(base.width)
                    } else {
                        f64::from(x + w) * dx
                    },
                    if y + h == l.height {
                        f64::from(base.height)
                    } else {
                        f64::from(y + h) * dy
                    },
                ];
                let tile_rect = camera.project(rect, bounds);
                if !tile_rect.intersects(rect) {
                    return None;
                }
                item.used_at = self.clock;
                Some((key.level, item, tile_rect))
            })
            .collect();
        self.displayed_level = drawn.iter().map(|(level, _, _)| *level).min();
        drawn.sort_by_key(|(level, _, _)| std::cmp::Reverse(*level));
        for (_, item, rect) in drawn {
            paint_texture(&painter, &item.texture, rect);
        }
        let Some([x0, y0, x1, y1]) = visible_tiles(visible, info.levels[level]) else {
            return Vec::new();
        };
        let mid_x = (x0 + x1) / 2;
        let mid_y = (y0 + y1) / 2;
        let mut tiles = Vec::new();
        // Limit traversal as well as actual reads on huge single-level TIFFs.
        let radius = 18;
        for y in mid_y.saturating_sub(radius).max(y0)..=mid_y.saturating_add(radius).min(y1) {
            for x in mid_x.saturating_sub(radius).max(x0)..=mid_x.saturating_add(radius).min(x1) {
                let tile = Tile { level, x, y };
                tiles.push(tile);
            }
        }
        tiles.sort_by_key(|tile| {
            u64::from(tile.x.abs_diff(mid_x)).pow(2) + u64::from(tile.y.abs_diff(mid_y)).pow(2)
        });
        tiles.truncate(MAX_VIEW_TILES);
        tiles
    }
}

fn visible_tiles([x0, y0, x1, y1]: [f64; 4], level: wsi::Level) -> Option<[u32; 4]> {
    let [dx, dy] = level.downsample;
    let [x0, y0, x1, y1] = [
        (x0 / dx).max(0.0),
        (y0 / dy).max(0.0),
        (x1 / dx).min(level.width.into()),
        (y1 / dy).min(level.height.into()),
    ];
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let step = f64::from(wsi::TILE);
    Some([
        (x0 / step).floor() as u32,
        (y0 / step).floor() as u32,
        ((x1 / step).ceil() as u32).saturating_sub(1),
        ((y1 / step).ceil() as u32).saturating_sub(1),
    ])
}

pub struct GrayGpu {
    state: egui_wgpu::RenderState,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
}

pub struct GrayTexture {
    bind: wgpu::BindGroup,
    params: wgpu::Buffer,
    first: f32,
    maximum: f32,
    entries: u32,
}

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct GrayParams {
    image: [f32; 4],
    center: f32,
    width: f32,
    first: f32,
    maximum: f32,
    entries: u32,
    function: u32,
    invert: u32,
    srgb_target: u32,
}

impl GrayGpu {
    pub fn new(state: egui_wgpu::RenderState) -> Self {
        let device = &state.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("DICOM view"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("DICOM view"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("DICOM view"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gray.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("DICOM view"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(state.target_format.into())],
            }),
            multiview: None,
            cache: None,
        });
        Self {
            state,
            layout,
            pipeline,
        }
    }

    pub fn upload(&self, frame: &GrayFrame) -> anyhow::Result<GrayTexture> {
        let device = &self.state.device;
        let limit = device.limits().max_texture_dimension_2d;
        anyhow::ensure!(
            frame.width.max(frame.height) <= limit,
            Text::pair(
                format!("DICOM 帧尺寸超出 GPU 纹理限制（{limit}）"),
                format!("Frame exceeds the GPU texture size limit ({limit} pixels)")
            )
        );
        let size = wgpu::Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("DICOM frame"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.state.queue.write_texture(
            texture.as_image_copy(),
            bytemuck::cast_slice(&frame.pixels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(frame.width * 4),
                rows_per_image: None,
            },
            size,
        );
        let (entries, first, maximum, values) = if let Some(lut) = &frame.voi {
            (
                lut.values.len() as u32,
                lut.first as f32,
                lut.maximum,
                lut.values
                    .iter()
                    .copied()
                    .map(u32::from)
                    .collect::<Vec<_>>(),
            )
        } else {
            (1, 0.0, 1.0, vec![0])
        };
        let lut = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("DICOM VOI LUT"),
            contents: bytemuck::cast_slice(&values),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("DICOM window"),
            size: size_of::<GrayParams>() as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("DICOM view"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lut.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
            ],
        });
        Ok(GrayTexture {
            bind,
            params,
            first,
            maximum,
            entries,
        })
    }

    pub fn paint(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        image: Rect,
        tex: &GrayTexture,
        window: Window,
        invert: bool,
    ) {
        if !image.intersects(canvas) || !image.is_positive() {
            return;
        }
        let rect = canvas.intersect(image);
        let uv = |pos: Pos2| {
            [
                (pos.x - image.min.x) / image.width(),
                (pos.y - image.min.y) / image.height(),
            ]
        };
        let a = uv(rect.min);
        let b = uv(rect.max);
        let params = GrayParams {
            image: [a[0], a[1], b[0], b[1]],
            center: window.center,
            width: window.width,
            first: tex.first,
            maximum: tex.maximum,
            entries: tex.entries,
            function: window.function as u32,
            invert: u32::from(invert),
            srgb_target: u32::from(self.state.target_format.is_srgb()),
        };
        self.state
            .queue
            .write_buffer(&tex.params, 0, bytemuck::bytes_of(&params));
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            GrayCallback {
                pipeline: self.pipeline.clone(),
                bind: tex.bind.clone(),
            },
        ));
    }
}

struct GrayCallback {
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
}

impl egui_wgpu::CallbackTrait for GrayCallback {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;
    #[test]
    fn native_scale_preserves_center_and_pixel_aspect() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(600., 400.));
        for dpi in [1., 1.5, 2.] {
            let mut cam = Camera::default();
            cam.fit(rect, [1000., 1500.]);
            cam.translate(vec2(25., 35.), [1000., 1500.], rect);
            let center = cam.center;
            cam.actual_size(dpi, rect, [1000., 1500.]);
            let projected = cam.project(rect, [100., 100., 110., 115.]);
            assert!((projected.width() * dpi - 10.).abs() < 0.001);
            assert!((projected.height() * dpi - 15.).abs() < 0.001);
            assert_eq!(cam.center, center);
            assert!(!cam.auto_fit);
        }
    }
}
