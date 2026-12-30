#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod dicom;
mod grid;
mod i18n;
mod navigator;
mod raster;
mod render;
mod source;
mod theme;
mod workstation;
mod wsi;

use eframe::{egui, egui_wgpu, wgpu};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if let Some(flag @ ("--inspect" | "--inspect-preview" | "--inspect-preview-low")) =
        first.as_deref().and_then(|arg| arg.to_str())
    {
        let path = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("用法：bitpath-viewer {flag} <路径>"))?;
        let path = PathBuf::from(path);
        return if flag == "--inspect" {
            source::inspect(&path)
        } else {
            raster::inspect_preview(&path, flag == "--inspect-preview-low")
        };
    }

    let mut setup = egui_wgpu::WgpuSetupCreateNew::default();
    if cfg!(target_os = "macos") {
        setup.instance_descriptor.backends = wgpu::Backends::METAL;
    } else if cfg!(target_os = "windows") {
        setup.instance_descriptor.backends = wgpu::Backends::DX12;
        setup
            .instance_descriptor
            .backend_options
            .dx12
            .shader_compiler = wgpu::Dx12Compiler::Fxc;
    }
    let icon = image::load_from_memory_with_format(
        include_bytes!("../assets/bitpath.png"),
        image::ImageFormat::Png,
    )?
    .into_rgba8();
    let (width, height) = icon.dimensions();
    let icon = egui::IconData {
        rgba: icon.into_raw(),
        width,
        height,
    };
    let native = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1260.0, 820.0])
            .with_min_inner_size([720.0, 500.0])
            .with_drag_and_drop(true)
            .with_icon(icon)
            // macOS: draw the toolbar into the title bar area (traffic lights stay native).
            .with_fullsize_content_view(cfg!(target_os = "macos"))
            .with_title_shown(!cfg!(target_os = "macos"))
            .with_titlebar_shown(!cfg!(target_os = "macos")),
        wgpu_options: egui_wgpu::WgpuConfiguration {
            wgpu_setup: setup.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    eframe::run_native(
        "BitPath Viewer",
        native,
        Box::new(move |cc| Ok(Box::new(app::Viewer::new(cc, first.map(PathBuf::from))))),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}
