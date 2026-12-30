use super::*;
use crate::raster::{Metadata, View, bands::Writer, color};
use egui::Pos2;
use image::ImageFormat;

#[test]
fn cached_png_prioritizes_visible_tiles_then_reads_ahead_and_releases_rows() -> Result<()> {
    let ctx = egui::Context::default();
    let size = (64, 2049);
    let mut writer = Writer::new(size)?;
    for y in 0..size.1 {
        writer.write_row(&[4, 5, (y % 256) as u8, 0].repeat(size.0 as usize))?;
    }
    let bands = Arc::new(writer.finish()?);
    let weak = Arc::downgrade(&bands);
    let strip = Strip {
        format: ImageFormat::Png,
        size,
        target: (1, 32),
        y: 0,
        pixels: Arc::new(egui::ColorImage::filled([1, 32], Color32::WHITE)),
    };
    let mut view = View::start(&ctx, &strip, Budget::for_window(&ctx));
    view.finish(Raster {
        format: ImageFormat::Png,
        size,
        metadata: Metadata::default(),
        original: None,
        detail: None,
        bands: Some(bands),
    });
    let mut camera = Camera::default();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(64., 128.));
    camera.actual_size(1., rect, view.size());
    camera.center_on([32., 700.], view.size());
    let mut draw = || {
        let mut plan = None;
        let _ = ctx.run(Default::default(), |ctx| {
            plan = view.large.as_mut().unwrap().draw(
                &ctx.debug_painter(),
                rect,
                &camera,
                &view.data,
                Style {
                    mode: Mode::Original,
                    aura: true,
                    selected: None,
                },
                None,
                Some((32, 700)),
            );
        });
        let Some(Plan::RasterTiles(request)) = plan else {
            return Ok(vec![]);
        };
        let batch = request.prepare(|| false)?;
        let keys: Vec<_> = batch.items.iter().map(|(key, _)| *key).collect();
        view.tiles(&ctx, batch);
        Ok::<_, anyhow::Error>(keys)
    };
    assert_eq!(draw()?, [(0, 512, 1)]);
    assert_eq!(draw()?, [(0, 1024, 1), (0, 0, 1)]);
    assert!(draw()?.is_empty());
    assert_eq!(
        view.large.as_ref().unwrap().sample((32, 700)),
        Some([4, 5, 188, 0])
    );
    view.detail_failed(anyhow::anyhow!("temporary file read failed"));
    assert!(view.preview_only());
    assert!(view.large.as_ref().unwrap().sample((32, 700)).is_none());
    drop(view);
    assert!(weak.upgrade().is_none());
    Ok(())
}

#[test]
fn mask_tiles_use_exact_ids_and_reject_outdated_highlights() -> Result<()> {
    let ctx = egui::Context::default();
    let strip = Strip {
        size: (4, 1),
        target: (1, 1),
        format: ImageFormat::Png,
        y: 0,
        pixels: Arc::new(ColorImage::filled([1, 1], Color32::BLACK)),
    };
    let mut canvas = Canvas::new(&ctx, &strip, Budget::for_window(&ctx));
    let mut style = Style {
        mode: Mode::Class,
        aura: false,
        selected: None,
    };
    let raster = Raster {
        format: ImageFormat::Png,
        size: strip.size,
        metadata: Metadata::default(),
        original: Some(Arc::new(Pixels {
            display: image::GrayImage::new(4, 1).into(),
            samples: Some(vec![0, 1, 32769, 65535]),
        })),
        bands: None,
        detail: None,
    };
    let prepare = |canvas: &mut Canvas, style| {
        let Some(Plan::RasterTiles(req)) = canvas.request(&raster, style, vec![(0, 0, 2)], None)
        else {
            panic!("expected a mask request")
        };
        req.prepare(|| false)
    };
    let classes = prepare(&mut canvas, style)?;
    assert_eq!(classes.items[0].1.pixels, [color(0), color(32769)]);
    assert_eq!(
        canvas.install(&ctx, classes, style),
        Some(vec![0, 1, 32769, 65535])
    );
    canvas.invalidate();
    style.mode = Mode::Instance;
    style.selected = Some(32769);
    let batch = prepare(&mut canvas, style)?;
    assert_eq!(batch.items[0].1.pixels[1], Color32::YELLOW);
    style.selected = None;
    canvas.install(&ctx, batch, style);
    assert!(canvas.tiles.is_empty());
    assert!(!canvas.pending);
    Ok(())
}

#[test]
fn texture_cache_evicts_old_tiles_and_respects_device_budget() {
    let ctx = egui::Context::default();
    let strip = Strip {
        size: (10000, 10000),
        target: (1, 1),
        format: ImageFormat::Jpeg,
        y: 0,
        pixels: Arc::new(ColorImage::filled([1, 1], Color32::BLACK)),
    };
    let style = Style {
        mode: Mode::Original,
        aura: false,
        selected: None,
    };
    for (low, limit) in [(true, 32), (false, 96)] {
        let mut budget = Budget::for_window(&ctx);
        budget.low = low;
        let mut canvas = Canvas::new(&ctx, &strip, budget);
        for i in 0..=limit {
            let key = ((i % 10) * SIDE, (i / 10) * SIDE, 1);
            let batch = TileBatch {
                style,
                sample: None,
                classes: None,
                items: vec![(key, (*strip.pixels).clone())],
            };
            canvas.clock += 1;
            canvas.install(&ctx, batch, style);
        }
        assert_eq!(canvas.tiles.len(), limit as usize);
        assert!(!canvas.tiles.contains_key(&(0, 0, 1)));
    }
}
