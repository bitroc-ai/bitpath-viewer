use super::volume::Volume;
use crate::i18n::Text;
use anyhow::{Result, ensure};
use eframe::{egui, egui_wgpu, wgpu};
use wgpu::util::DeviceExt;

pub struct Gpu {
    state: egui_wgpu::RenderState,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}
pub struct Texture {
    voxels: wgpu::TextureView,
    maxima: wgpu::TextureView,
}

// A brick owns interpolation cells, so its bound includes the positive-side
// voxel on all three axes. Padding (NaN) contributes no intensity.
fn brick_maxima(volume: &Volume) -> (wgpu::Extent3d, Vec<f32>) {
    let [w, h, d] = volume.grid.dims;
    let [bw, bh, bd] = [w, h, d].map(|n| n.div_ceil(8));
    let mut maxima = vec![f32::NEG_INFINITY; bw * bh * bd];
    for bz in 0..bd {
        for by in 0..bh {
            let row = &mut maxima[(bz * bh + by) * bw..][..bw];
            for z in bz * 8..((bz + 1) * 8 + 1).min(d) {
                for y in by * 8..((by + 1) * 8 + 1).min(h) {
                    let offset = (z * h + y) * w;
                    for (bx, bound) in row.iter_mut().enumerate() {
                        let start = bx * 8;
                        let samples = &volume.data[offset + start..offset + (start + 9).min(w)];
                        *bound = samples.iter().copied().fold(*bound, f32::max);
                    }
                }
            }
        }
    }
    (
        wgpu::Extent3d {
            width: bw as u32,
            height: bh as u32,
            depth_or_array_layers: bd as u32,
        },
        maxima,
    )
}
impl Gpu {
    pub fn new(state: egui_wgpu::RenderState) -> Self {
        let device = &state.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("CT/MR volume"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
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
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("CT/MR reslicing"),
            source: wgpu::ShaderSource::Wgsl(include_str!("volume.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("CT/MR reslicing"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(state.target_format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Self {
            state,
            pipeline,
            layout,
        }
    }
    pub fn upload(&self, v: &Volume) -> Result<Texture> {
        let d = &self.state.device;
        let [width, height, depth_or_array_layers] = v.grid.dims.map(|x| x as u32);
        ensure!(
            *v.grid.dims.iter().max().unwrap() <= d.limits().max_texture_dimension_3d as usize,
            Text::pair(
                "体数据尺寸超过 GPU 的三维纹理上限",
                "Volume exceeds the GPU 3D texture limit"
            )
        );
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers,
        };
        let tex = d.create_texture(&wgpu::TextureDescriptor {
            label: Some("Calibrated DICOM voxels"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        // Transfer a slice at a time to bound transient staging allocations.
        for (z, plane) in v.data.chunks_exact((width * height) as usize).enumerate() {
            let mut dst = tex.as_image_copy();
            dst.origin.z = z as u32;
            self.state.queue.write_texture(
                dst,
                bytemuck::cast_slice(plane),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    depth_or_array_layers: 1,
                    ..size
                },
            );
        }
        let (extent, bounds) = brick_maxima(v);
        let maxima = d.create_texture_with_data(
            &self.state.queue,
            &wgpu::TextureDescriptor {
                label: Some("DICOM brick maxima"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(&bounds),
        );
        Ok(Texture {
            voxels: tex.create_view(&Default::default()),
            maxima: maxima.create_view(&Default::default()),
        })
    }
    pub fn draw(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        tex: &Texture,
        mut values: [[f32; 4]; 7],
    ) {
        values[6][1] = if self.state.target_format.is_srgb() {
            1.
        } else {
            0.
        };
        let device = &self.state.device;
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&values),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&tex.voxels),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&tex.maxima),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: buffer.as_entire_binding(),
                },
            ],
        });
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            Callback(self.pipeline.clone(), bind),
        ));
    }
}
struct Callback(wgpu::RenderPipeline, wgpu::BindGroup);
impl egui_wgpu::CallbackTrait for Callback {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        pass.set_pipeline(&self.0);
        pass.set_bind_group(0, &self.1, &[]);
        pass.draw(0..3, 0..1);
    }
}
