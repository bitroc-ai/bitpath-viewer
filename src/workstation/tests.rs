use super::*;
use crate::dicom::{self, Decoder};
use std::path::Path;

#[test]
fn oblique_axes_preserve_distance_and_handedness() {
    let rotate = |p: Point| p.rotate(X, 0.5).rotate(Z, -0.7);
    assert!((rotate(X).cross(rotate(Y)) - rotate(Z)).norm() < 1e-5);
    assert!((rotate(X * 3. + Y * 4.).norm() - 5.).abs() < 1e-5);
}

// Opt in with a local CT or MR directory. Screen captures are optional and stay in the specified local directory.
#[test]
#[ignore = "requires BITPATH_TEST_STUDY and a GPU"]
fn local_study_geometry_and_gpu() {
    let path = std::env::var("BITPATH_TEST_STUDY").unwrap();
    let cat = Arc::new(dicom::catalog(Path::new(&path), || false).unwrap());
    let number = std::env::var("BITPATH_TEST_SERIES")
        .unwrap()
        .parse::<i32>()
        .unwrap();
    let (study, series) = cat
        .studies
        .iter()
        .enumerate()
        .find_map(|(i, s)| Some((i, s.series.iter().position(|se| se.number == Some(number))?)))
        .unwrap();
    let sel = Selection {
        study,
        series,
        stack: std::env::var("BITPATH_TEST_PHASE")
            .ok()
            .map(|v| {
                cat.studies[study].series[series]
                    .stacks
                    .iter()
                    .position(|s| s.phase == v.parse().ok())
                    .unwrap()
            })
            .unwrap_or(0),
    };
    cine::check_playback(&cat, sel);
    let state = pollster::block_on(egui_wgpu::RenderState::create(
        &Default::default(),
        &wgpu::Instance::default(),
        None,
        Default::default(),
    ))
    .unwrap();
    let ctx = egui::Context::default();
    let mut desk = Desk::new(state.clone(), &ctx, cat.clone(), sel, 0);
    fn ready(p: &mut Pane, g: &Gpu) {
        let start = std::time::Instant::now();
        while p.job.is_some() {
            p.poll(g);
            assert!(start.elapsed().as_secs() < 120);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(p.error.is_none(), "{:?}", p.error);
    }
    ready(&mut desk.primary, &desk.gpu);
    let loaded = desk.primary.loaded.as_ref().unwrap();
    let v = &loaded.vol;
    let g = &v.grid;
    assert!(g.spatial);
    let mut dec = Decoder::default();
    for i in [0, g.dims[2] / 2, g.dims[2] - 1] {
        let f = &sel.stack(&cat).frames[i];
        let raw = dec.decode(f).unwrap();
        let (x, y) = (raw.width / 2, raw.height / 2);
        let geom = f.geometry.unwrap();
        let spacing = f.patient_spacing.unwrap();
        let world = Point::from(geom.position)
            + Point::from(geom.row) * (x as f32 * spacing[1] as f32)
            + Point::from(geom.col) * (y as f32 * spacing[0] as f32);
        let q = g.voxel(world);
        assert!((q - Point([x as f32, y as f32, i as f32])).norm() < 0.002);
        let val = raw.pixels[(y * raw.width + x) as usize];
        if val.is_finite() {
            assert!((v.sample(world).unwrap() - val).abs() < 0.2);
        }
    }
    // Preserve geometry when source order changes, and never substitute an
    // equal slice index when the reference frame or coverage does not match.
    let source = sel.stack(&cat);
    let mut altered = dicom::Stack {
        is_reference: false,
        label: source.label.clone(),
        frames: source.frames.clone(),
        sort: source.sort.clone(),
        phase: source.phase,
        contrasts: source.contrasts.clone(),
    };
    altered.frames.reverse();
    let index = g.dims[2] / 3;
    assert_eq!(
        cine::nearest(source, index, &altered),
        Some(g.dims[2] - 1 - index)
    );
    altered.frames.truncate(1);
    assert!(cine::nearest(source, index, &altered).is_none());
    altered.frames[0].reference = None;
    assert!(matches!(
        cine::match_point(source, g.voxel(g.center()), &altered),
        cine::Match::Unavailable
    ));
    let center = g.center();
    let r = Region {
        center,
        u: X,
        v: Y,
        radii: [3., 4.],
    };
    assert!(r.mean(v).unwrap().is_finite());
    let timeline = cine::phases(&cat, sel);
    if timeline.len() > 1 {
        assert!(timeline.windows(2).all(|w| w[0].0 < w[1].0));
        for &(_, st) in &timeline {
            assert_eq!(
                cine::nearest(
                    sel.stack(&cat),
                    g.dims[2] / 2,
                    Selection { stack: st, ..sel }.stack(&cat)
                ),
                Some(g.dims[2] / 2)
            );
        }
        desk.primary.mark = Some(Mark::Roi(r));
        desk.start_curve(&ctx);
        let job = desk.curve_job.take().unwrap();
        let curve = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(180))
            .unwrap()
            .unwrap();
        assert_eq!(curve.samples.len(), timeline.len());
        assert!(curve.samples.iter().all(|p| p.1.is_finite()));
        assert!(curve.samples.windows(2).all(|w| w[0].0 < w[1].0));
    }
    if let Ok(num) = std::env::var("BITPATH_TEST_COMPARE") {
        let num = num.parse::<i32>().unwrap();
        let series = cat.studies[study]
            .series
            .iter()
            .position(|se| se.number == Some(num))
            .unwrap();
        desk.select(
            &ctx,
            1,
            Selection {
                study,
                series,
                stack: 0,
            },
        );
        ready(desk.others[0].as_mut().unwrap(), &desk.gpu);
        desk.primary.point = center;
        desk.sync(0);
        let b = desk.others[0].as_ref().unwrap();
        let target = &b.loaded.as_ref().unwrap().vol.grid;
        assert!(target.shares(&desk.primary.loaded.as_ref().unwrap().vol.grid));
        assert!(!b.outside);
        assert!((b.point - center).norm() <= target.steps[2].norm() * 0.51);
        desk.others.push(None);
        desk.select(
            &ctx,
            2,
            Selection {
                study,
                series,
                stack: 0,
            },
        );
        ready(desk.others[1].as_mut().unwrap(), &desk.gpu);
        desk.sync(1);
        assert!(
            (desk.others[0].as_ref().unwrap().point - desk.others[1].as_ref().unwrap().point)
                .norm()
                < 0.01
        );
        desk.mode = Mode::Compare;
        render_preview(&state, &ctx, &mut desk, vec![]);
    }

    crate::theme::install_fonts(&ctx);
    let before = desk.primary.point;
    let mut surface_pixel = None;
    for (name, mode, slab, surface) in [
        ("mpr", Mode::Mpr, 0, true),
        ("mip", Mode::Mpr, 1, true),
        ("minip", Mode::Mpr, 2, true),
        ("avg", Mode::Mpr, 3, true),
        ("surface", Mode::ThreeD, 0, true),
        ("volume", Mode::ThreeD, 0, false),
    ] {
        desk.mode = mode;
        desk.slab = slab;
        desk.surface = surface;
        desk.threshold = desk.primary.loaded.as_ref().unwrap().vol.surface_level();
        let img = render_preview(&state, &ctx, &mut desk, vec![]);
        if name == "surface" {
            surface_pixel = img
                .enumerate_pixels()
                .filter(|(x, y, p)| {
                    *x > 200 && *x < 800 && *y > 160 && *y < 550 && p[0] > 100 && p[1] < p[0]
                })
                .nth(100)
                .map(|(x, y, _)| pos2(x as f32 + 0.5, y as f32 + 0.5));
        }
        assert!(
            img.enumerate_pixels()
                .filter(|(_, y, p)| *y > 150 && p[0] > 65)
                .count()
                > 500,
            "Empty {name}"
        );
        if let Ok(dir) = std::env::var("BITPATH_TEST_SCREENSHOTS") {
            img.save(Path::new(&dir).join(format!("{number}-{name}.png")))
                .unwrap();
        }
    }
    desk.mode = Mode::Mpr;
    render_preview(&state, &ctx, &mut desk, vec![]);
    let pos = pos2(170., 350.);
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render_preview(
        &state,
        &ctx,
        &mut desk,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    render_preview(&state, &ctx, &mut desk, vec![press(false)]);
    assert_ne!(desk.primary.point, before);
    desk.mode = Mode::ThreeD;
    desk.surface = true;
    render_preview(&state, &ctx, &mut desk, vec![]);
    let pos = surface_pixel.expect("visible 3D material");
    let press = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    render_preview(
        &state,
        &ctx,
        &mut desk,
        vec![egui::Event::PointerMoved(pos), press(true)],
    );
    render_preview(&state, &ctx, &mut desk, vec![press(false)]);
    assert!(desk.mode == Mode::Mpr);
    assert!(
        desk.primary
            .loaded
            .as_ref()
            .unwrap()
            .vol
            .sample(desk.primary.point)
            .unwrap()
            + 0.02
            >= desk.threshold
    );
    for tool in [Tool::Length, Tool::Roi] {
        desk.tool = tool;
        let start = pos2(255., 340.);
        let end = pos2(285., 360.);
        let event = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render_preview(&state, &ctx, &mut desk, vec![]);
        render_preview(
            &state,
            &ctx,
            &mut desk,
            vec![egui::Event::PointerMoved(start), event(start, true)],
        );
        render_preview(
            &state,
            &ctx,
            &mut desk,
            vec![egui::Event::PointerMoved(end)],
        );
        render_preview(&state, &ctx, &mut desk, vec![event(end, false)]);
        match desk.primary.mark {
            Some(Mark::Length(a, b)) if tool == Tool::Length => assert!((a - b).norm() > 0.),
            Some(Mark::Roi(r)) if tool == Tool::Roi => {
                assert!(r.radii.iter().all(|&v| v > 0.));
                assert!(desk.primary.mark_value.is_some());
            }
            _ => panic!("Measurement drag did not update the active tool"),
        }
    }
}
fn render_preview(
    state: &egui_wgpu::RenderState,
    ctx: &egui::Context,
    desk: &mut Desk,
    events: Vec<egui::Event>,
) -> image::RgbaImage {
    let (w, h) = (1024, 640);
    let dims = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))),
            events,
            ..Default::default()
        },
        |ctx| desk.show(ctx, Language::Chinese),
    );
    let d = &state.device;
    let q = &state.queue;
    let mut renderer = state.renderer.write();
    for (id, delta) in &output.textures_delta.set {
        renderer.update_texture(d, q, *id, delta);
    }
    let jobs = ctx.tessellate(output.shapes, 1.);
    let dst = d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: dims,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: state.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let buffer = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (w * h * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = d.create_command_encoder(&Default::default());
    let sd = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [w, h],
        pixels_per_point: 1.,
    };
    let extra = renderer.update_buffers(d, q, &mut encoder, &jobs, &sd);
    let view = dst.create_view(&Default::default());
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &sd);
    }
    encoder.copy_texture_to_buffer(
        dst.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
        },
        dims,
    );
    q.submit(extra.into_iter().chain([encoder.finish()]));
    let (tx, rx) = mpsc::channel();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
    d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.recv().unwrap().unwrap();
    image::RgbaImage::from_raw(w, h, buffer.slice(..).get_mapped_range().to_vec()).unwrap()
}
