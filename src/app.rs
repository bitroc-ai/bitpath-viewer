#[cfg(not(target_os = "macos"))]
use crate::source::WSI_EXTENSIONS;
use crate::{
    dicom::{Catalog, GrayFrame, VoiFunction, Window},
    i18n::{Language, Text},
    render::{self, Camera, GrayGpu, GrayTexture, SlideCanvas},
    source::{Event, Plan, Selection, Ticket, Worker},
    theme::{self, Palette, ThemeMode},
    wsi,
};
use eframe::egui::{
    self, Align, Align2, Context, CornerRadius, FontId, Key, Rect, RichText, Sense, Stroke, pos2,
    vec2,
};
use std::{path::PathBuf, sync::Arc};

use crate::navigator;

struct SlideView {
    navigator: navigator::Navigator,
    info: wsi::Info,
    canvas: SlideCanvas,
    requested: Vec<wsi::Tile>,
    associated_name: Option<String>,
    associated: Option<(egui::TextureHandle, [u32; 2])>,
}

struct ExamView {
    catalog: Arc<Catalog>,
    selection: Selection,
    index: usize,
    displayed_index: Option<usize>,
    frame: Option<Arc<GrayFrame>>,
    texture: Option<GrayTexture>,
    window: Option<Window>,
    inverted: bool,
    scroll: f32,
}

enum Content {
    Raster(Box<crate::raster::View>),
    Empty,
    Slide(Box<SlideView>),
    Exam(Box<ExamView>),
}

pub struct Viewer {
    worker: Worker,
    gpu: GrayGpu,
    ticket: Ticket,
    content: Content,
    camera: Camera,
    path: Option<PathBuf>,
    error: Option<anyhow::Error>,
    loading: bool,
    info: bool,
    theme: ThemeMode,
    language: Language,
}

impl Viewer {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let theme = ThemeMode::Night;
        theme::install_fonts(ctx);
        theme::apply_theme(ctx, theme);
        let mut app = Self {
            worker: Worker::new(ctx.clone()),
            gpu: GrayGpu::new(
                cc.wgpu_render_state
                    .clone()
                    .expect("wgpu renderer required"),
            ),
            ticket: Ticket::default(),
            content: Content::Empty,
            camera: Camera::default(),
            path: None,
            error: None,
            loading: false,
            info: true,
            theme,
            language: Language::default(),
        };
        if let Some(path) = start {
            app.set_source(Some(path));
        }
        app
    }

    fn set_source(&mut self, path: Option<PathBuf>) {
        self.ticket = self.worker.set_source(path.clone());
        self.content = Content::Empty;
        self.camera = Camera::default();
        self.loading = path.is_some();
        self.path = path;
        self.error = None;
    }

    fn open_dialog(&mut self, folder: bool) {
        let lang = self.language;
        let mut dialog = rfd::FileDialog::new();
        if let Some(path) = &self.path {
            dialog = dialog.set_directory(if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or(path)
            });
        }
        let path = if folder {
            dialog
                .set_title(lang.text("打开 DICOM 检查目录", "Open DICOM Study Folder"))
                .pick_folder()
        } else {
            // Cocoa merges filters and has no unrestricted filter choice.
            // Use a descriptive title there so extensionless datasets stay selectable.
            #[cfg(target_os = "macos")]
            let path = dialog
                .set_title(lang.text(
                    "打开影像（.svs、.kfb、.tiff、.dcm、.jpg、.png、.webp 等）",
                    "Open Image (.svs, .kfb, .tiff, .dcm, .jpg, .png, .webp, and more)",
                ))
                .pick_file();
            #[cfg(not(target_os = "macos"))]
            let path = {
                let supported = [
                    WSI_EXTENSIONS,
                    &["jpg", "jpeg", "png", "webp"],
                    &["dcm", "dicom", "ima"],
                ]
                .concat();
                dialog
                    .set_title(lang.text("打开影像", "Open Image"))
                    .add_filter(lang.text("影像文件", "Image Files"), &supported)
                    .add_filter(lang.text("全片切片", "Whole Slide Images"), WSI_EXTENSIONS)
                    .add_filter("JPEG / PNG / WebP", &["jpg", "jpeg", "png", "webp"])
                    .add_filter("DICOM", &["dcm", "dicom", "ima"])
                    .add_filter(lang.text("所有文件", "All Files"), &["*"])
                    .pick_file()
            };
            path
        };
        if let Some(path) = path {
            self.set_source(Some(path));
        }
    }

    fn poll(&mut self, ctx: &Context) {
        while let Ok((ticket, event)) = self.worker.events.try_recv() {
            if ticket.source != self.ticket.source {
                continue;
            }
            match event {
                Event::Raster(image) => {
                    self.content = Content::Raster(Box::new(crate::raster::View::new(image)));
                    self.loading = false;
                }
                Event::Slide(info) => {
                    self.content = Content::Slide(Box::new(SlideView {
                        navigator: Default::default(),
                        info,
                        canvas: SlideCanvas::default(),
                        requested: Vec::new(),
                        associated_name: None,
                        associated: None,
                    }));
                }
                Event::Exam(catalog) => {
                    let selection = Selection::default();
                    self.content = Content::Exam(Box::new(ExamView {
                        catalog,
                        selection,
                        index: 0,
                        displayed_index: None,
                        frame: None,
                        texture: None,
                        window: None,
                        inverted: false,
                        scroll: 0.0,
                    }));
                    self.request_frame(selection, 0, true);
                }
                Event::Preview(result) => {
                    self.loading = false;
                    if let Content::Slide(slide) = &mut self.content {
                        match result {
                            Ok(image) => {
                                slide.canvas.preview =
                                    Some(render::texture(ctx, "wsi overview", &image))
                            }
                            Err(error) => {
                                self.error =
                                    Some(error.context(Text::pair(
                                        "全片预览",
                                        "Couldn’t load slide preview",
                                    )))
                            }
                        }
                    }
                }
                Event::Tile(tile, result) if ticket == self.ticket => {
                    if let Content::Slide(slide) = &mut self.content {
                        match result {
                            Ok(image) => slide.canvas.insert(ctx, tile, &image),
                            Err(error) => {
                                slide.canvas.fail(tile);
                                self.error = Some(error.context(Text::pair(
                                    "图块读取失败",
                                    "Couldn’t load image tile",
                                )));
                            }
                        }
                    }
                }
                Event::Frame { index, data } if ticket == self.ticket => {
                    self.loading = false;
                    if let Content::Exam(exam) = &mut self.content {
                        match self.gpu.upload(&data) {
                            Ok(texture) => {
                                exam.index = index;
                                exam.displayed_index = Some(index);
                                let old_default =
                                    exam.frame.as_ref().map(|frame| frame.default_window);
                                if exam.window.is_none()
                                    || exam.window == old_default
                                    || (exam
                                        .window
                                        .is_some_and(|w| w.function == VoiFunction::Lookup)
                                        && data.voi.is_none())
                                {
                                    exam.window = Some(data.default_window);
                                }
                                exam.frame = Some(data);
                                exam.texture = Some(texture);
                            }
                            Err(error) => self.error = Some(error),
                        }
                    }
                }
                Event::Associated(name, image) if ticket == self.ticket => {
                    self.loading = false;
                    if let Content::Slide(slide) = &mut self.content {
                        let dimensions = [image.width(), image.height()];
                        let thumbnail;
                        let displayed = if image.width().max(image.height()) > 4096 {
                            thumbnail = image::DynamicImage::ImageRgba8(image)
                                .thumbnail(4096, 4096)
                                .into_rgba8();
                            &thumbnail
                        } else {
                            &image
                        };
                        slide.associated =
                            Some((render::texture(ctx, &name, displayed), dimensions));
                        slide.associated_name = Some(name);
                        self.camera.auto_fit = true;
                    }
                }
                Event::Failure(error) if ticket == self.ticket => {
                    self.loading = false;
                    self.error = Some(error);
                }
                _ => {}
            }
        }
    }

    fn request_frame(&mut self, selection: Selection, index: usize, reset: bool) {
        let Content::Exam(exam) = &mut self.content else {
            return;
        };
        if reset {
            exam.frame = None;
            exam.texture = None;
            exam.window = None;
            exam.displayed_index = None;
            exam.inverted = false;
            exam.scroll = 0.0;
            self.camera.auto_fit = true;
        }
        exam.selection = selection;
        exam.index = index;
        self.ticket = self.worker.plan(Plan::Frame {
            selection,
            index,
            first_available: reset,
        });
        self.error = None;
        self.loading = true;
    }

    fn step(&mut self, delta: i32) {
        if let Content::Exam(exam) = &self.content {
            let last = exam.selection.stack(&exam.catalog).frames.len() - 1;
            let index = exam.index.saturating_add_signed(delta as isize).min(last);
            if index != exam.index {
                self.request_frame(exam.selection, index, false);
            }
        }
    }

    fn show_associated(&mut self, name: Option<String>) {
        let Content::Slide(slide) = &mut self.content else {
            return;
        };
        if slide.associated_name == name && !self.loading {
            return;
        }
        self.error = None;
        self.loading = name.is_some();
        slide.associated = None;
        slide.associated_name = name.clone();
        slide.requested.clear();
        slide.navigator = Default::default();
        self.camera.auto_fit = true;
        self.ticket = self.worker.plan(name.map_or(Plan::Idle, Plan::Associated));
    }

    fn toolbar(&mut self, ctx: &Context) -> bool {
        let mut actual_size = false;
        let lang = self.language;
        let p = self.theme.palette();
        let mut theme_changed = false;
        egui::TopBottomPanel::top("toolbar")
            .exact_height(42.0)
            .frame(theme::toolbar_frame(p))
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if theme::toolbar_button(ui, p, lang.text("打开文件", "Open File"), false, true)
                        .on_hover_text(format!(
                            "⌘ / Ctrl + O · JPEG / PNG / WebP / DICOM / {}",
                            crate::source::WSI_EXTENSIONS.join(" / ")
                        ))
                        .clicked()
                    {
                        self.open_dialog(false);
                    }
                    if theme::toolbar_button(
                        ui,
                        p,
                        lang.text("打开文件夹", "Open Folder"),
                        false,
                        true,
                    )
                    .on_hover_text(
                        lang.text("扫描本地 DICOM 检查目录", "Open a folder of DICOM images"),
                    )
                    .clicked()
                    {
                        self.open_dialog(true);
                    }

                    if theme::toolbar_button(
                        ui,
                        p,
                        lang.text("关闭", "Close"),
                        false,
                        self.path.is_some(),
                    )
                    .on_hover_text(lang.text("关闭当前影像", "Close current image"))
                    .clicked()
                    {
                        self.set_source(None);
                    }
                    ui.add_space(4.0);
                    theme::toolbar_divider(ui, p);
                    ui.add_space(4.0);
                    let has_image = !matches!(self.content, Content::Empty);
                    if theme::toolbar_button(
                        ui,
                        p,
                        lang.text("适应窗口", "Fit to Window"),
                        false,
                        has_image,
                    )
                    .on_hover_text("F")
                    .clicked()
                    {
                        self.camera.auto_fit = true;
                    }
                    let ready = match &self.content {
                        Content::Raster(_) => true,
                        Content::Slide(s) => s.associated_name.is_none() || s.associated.is_some(),
                        Content::Exam(e) => e.frame.is_some(),
                        Content::Empty => false,
                    };

                    actual_size = theme::toolbar_button(
                        ui,
                        p,
                        lang.text("原始大小", "Actual Size"),
                        false,
                        ready,
                    )
                    .on_hover_text(lang.text("100% · 按原图像素显示", "100% · Native pixel size"))
                    .clicked();
                    let rect = ctx.input(|i| i.content_rect());
                    let zoom = |camera: &mut Camera, factor| {
                        camera.scale_for_toolbar(factor, rect);
                    };
                    if theme::toolbar_button(ui, p, "−", false, has_image)
                        .on_hover_text(lang.text("缩小", "Zoom out"))
                        .clicked()
                    {
                        zoom(&mut self.camera, 0.8);
                    }
                    if theme::toolbar_button(ui, p, "+", false, has_image)
                        .on_hover_text(lang.text("放大", "Zoom in"))
                        .clicked()
                    {
                        zoom(&mut self.camera, 1.25);
                    }
                    if theme::toolbar_button(ui, p, lang.text("信息", "Info"), self.info, has_image)
                        .on_hover_text(
                            lang.text("切换右侧检查信息栏", "Show or hide image details"),
                        )
                        .clicked()
                    {
                        self.info = !self.info;
                    }

                    if let Some(path) = &self.path {
                        ui.add_space(4.0);
                        theme::toolbar_divider(ui, p);
                        ui.add_space(6.0);
                        let name = path
                            .file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy();
                        let max_name_w = (ui.available_width() - 120.0).max(0.0);
                        ui.scope(|ui| {
                            ui.set_max_width(max_name_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(name)
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_secondary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.display().to_string());
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        theme_changed =
                            theme::toolbar_preferences(ui, &mut self.language, &mut self.theme, p);
                    });
                });
            });
        if theme_changed {
            theme::apply_theme(ctx, self.theme);
        }
        actual_size
    }

    fn status(&self, ctx: &Context) {
        let p = self.theme.palette();
        egui::TopBottomPanel::bottom("status")
            .exact_height(28.0)
            .frame(theme::status_frame(p))
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                            .font(FontId::proportional(12.0))
                            .color(p.text_muted),
                    );
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        self.status_details(ctx, ui, p);
                    });
                });
            });
    }

    fn status_details(&self, ctx: &Context, ui: &mut egui::Ui, p: Palette) {
        let lang = self.language;
        let status_font = FontId::proportional(12.0);
        if self.loading {
            ui.spinner();
            ui.label(
                RichText::new(lang.text("正在读取影像…", "Loading image…"))
                    .font(status_font.clone())
                    .color(p.text_secondary),
            );
        } else if let Content::Exam(exam) = &self.content {
            ui.label(
                RichText::new({
                    let n = exam.index + 1;
                    let total = exam.selection.stack(&exam.catalog).frames.len();
                    match lang {
                        Language::Chinese => format!("第 {n} / {total} 帧"),
                        Language::English => format!("Frame {n} of {total}"),
                    }
                })
                .font(status_font.clone())
                .color(p.text_secondary),
            );
            if let Some(shown) = exam.displayed_index.filter(|i| *i != exam.index) {
                ui.label(
                    RichText::new(match lang {
                        Language::Chinese => format!("画布仍显示第 {} 帧", shown + 1),
                        Language::English => format!("Showing frame {}", shown + 1),
                    })
                    .font(status_font.clone())
                    .color(p.text_muted),
                );
            }
        }
        if !self.loading && !matches!(self.content, Content::Empty) {
            ui.label(
                RichText::new(format!(
                    "{:.1}%",
                    self.camera.pixel_scale() * f64::from(ctx.pixels_per_point()) * 100.0
                ))
                .font(status_font.clone())
                .color(p.text_secondary),
            );
        } else if !self.loading {
            ui.label(
                RichText::new(lang.text("本地 · 只读", "Local files · Read-only"))
                    .font(status_font.clone())
                    .color(p.text_muted),
            );
        }
        if let Some(error) = &self.error {
            let error = lang.diagnostic(error);
            ui.add_space(4.0);
            theme::toolbar_divider(ui, p);
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(RichText::new(&error).font(status_font).color(p.error_text))
                    .truncate(),
            )
            .on_hover_text(error);
        }
    }

    fn sidebar(&mut self, ctx: &Context) {
        let lang = self.language;
        if !self.info || matches!(self.content, Content::Empty) {
            return;
        }
        let p = self.theme.palette();
        let mut selected = None;
        let mut image = None;
        egui::SidePanel::right("info")
            .frame(theme::sidebar_frame(p))
            .default_width(276.0)
            .width_range(228.0..=360.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| match &mut self.content {
                        Content::Raster(view) => view.sidebar(ui, &mut self.camera, lang, p),
                        Content::Slide(slide) => {
                            let base = slide.info.levels[0];
                            theme::section_title(ui, p, lang.text("全片切片", "Whole Slide Image"));
                            ui.label(
                                RichText::new(&slide.info.format)
                                    .font(FontId::proportional(12.5))
                                    .color(p.accent_text),
                            );
                            ui.add_space(4.0);
                            theme::kv_row(
                                ui,
                                p,
                                lang.text("图像尺寸", "Dimensions"),
                                RichText::new(format!("{} × {} px", base.width, base.height))
                                    .font(FontId::proportional(12.5))
                                    .color(p.text_primary),
                            );
                            theme::kv_row(
                                ui,
                                p,
                                lang.text("原始层级", "Pyramid levels"),
                                RichText::new(slide.info.levels.len().to_string())
                                    .font(FontId::proportional(12.5))
                                    .color(p.text_primary),
                            );
                            if let Some([x, y]) = slide.info.mpp {
                                theme::kv_row(
                                    ui,
                                    p,
                                    lang.text("像素间距", "Pixel spacing"),
                                    RichText::new(format!("{x:.4} × {y:.4} μm"))
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_primary),
                                );
                            }
                            if slide.info.has_icc {
                                theme::kv_row(
                                    ui,
                                    p,
                                    lang.text("色彩空间", "Color space"),
                                    RichText::new("ICC → sRGB")
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_secondary),
                                );
                            }
                            if !slide.info.associated.is_empty() {
                                theme::section_divider(ui, p);
                                theme::section_title(ui, p, lang.text("图像", "Images"));
                                if theme::selectable_row(
                                    ui,
                                    p,
                                    slide.associated_name.is_none(),
                                    lang.text("全片", "Whole slide"),
                                )
                                .clicked()
                                {
                                    image = Some(None);
                                }
                                for name in &slide.info.associated {
                                    let label = match name.as_str() {
                                        "label" => lang.text("标签", "Slide label"),
                                        "macro" => lang.text("宏观图", "Overview"),
                                        "preview" | "thumbnail" => lang.text("缩略图", "Thumbnail"),
                                        _ => name,
                                    };
                                    if theme::selectable_row(
                                        ui,
                                        p,
                                        slide.associated_name.as_ref() == Some(name),
                                        label,
                                    )
                                    .clicked()
                                    {
                                        image = Some(Some(name.clone()));
                                    }
                                }
                            }
                            if slide.associated_name.is_none() {
                                theme::section_divider(ui, p);
                                theme::section_title(
                                    ui,
                                    p,
                                    lang.text("全景导航", "Slide navigator"),
                                );
                                slide.navigator.show(
                                    ui,
                                    &mut self.camera,
                                    [base.width.into(), base.height.into()],
                                    slide.canvas.preview.as_ref(),
                                    lang,
                                    p,
                                );
                                if let Some(target) = slide.requested.first().map(|tile| tile.level)
                                {
                                    let level = slide.canvas.displayed_level;
                                    let label = match level {
                                        Some(i) if i == target => format!("L{i}"),
                                        Some(i) => format!("L{i} → L{target}"),
                                        None => {
                                            format!("{} → L{target}", lang.text("预览", "Preview"))
                                        }
                                    };
                                    theme::kv_row(
                                        ui,
                                        p,
                                        lang.text("当前层级", "Current level"),
                                        label,
                                    );
                                    if let Some(i) = level {
                                        let l = slide.info.levels[i];
                                        theme::kv_row(
                                            ui,
                                            p,
                                            lang.text("层级尺寸", "Level dimensions"),
                                            format!("{} × {} px", l.width, l.height),
                                        );
                                    }
                                }
                            }
                        }
                        Content::Exam(exam) => {
                            theme::section_title(ui, p, lang.text("DICOM 检查", "DICOM Study"));
                            let active = exam.selection;
                            for (si, study) in exam.catalog.studies.iter().enumerate() {
                                egui::CollapsingHeader::new(
                                    RichText::new(study.label.get(lang))
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_secondary),
                                )
                                .id_salt(&study.uid)
                                .default_open(si == active.study)
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 3.0;
                                    for (se, series) in study.series.iter().enumerate() {
                                        let label = format!(
                                            "{} · {}",
                                            series.modality,
                                            series.label.get(lang)
                                        );
                                        let choice = Selection {
                                            study: si,
                                            series: se,
                                            stack: 0,
                                        };
                                        let same_series = active.study == si && active.series == se;
                                        if theme::selectable_row(ui, p, same_series, &label)
                                            .on_hover_text(&series.uid)
                                            .clicked()
                                            && !same_series
                                        {
                                            selected = Some(choice);
                                        }
                                        if same_series && series.stacks.len() > 1 {
                                            ui.indent(&series.uid, |ui| {
                                                ui.spacing_mut().item_spacing.y = 3.0;
                                                for (st, stack) in series.stacks.iter().enumerate()
                                                {
                                                    let stack_label = format!(
                                                        "{} ({})",
                                                        stack.label.get(lang),
                                                        stack.frames.len()
                                                    );
                                                    if theme::selectable_row(
                                                        ui,
                                                        p,
                                                        active.stack == st,
                                                        &stack_label,
                                                    )
                                                    .clicked()
                                                        && active.stack != st
                                                    {
                                                        selected = Some(Selection {
                                                            stack: st,
                                                            ..choice
                                                        });
                                                    }
                                                }
                                            });
                                        }
                                    }
                                });
                            }
                            let series = &exam.catalog.studies[active.study].series[active.series];
                            let stack = active.stack(&exam.catalog);
                            theme::section_divider(ui, p);
                            theme::kv_wrapped(
                                ui,
                                p,
                                lang.text("层序", "Slice order"),
                                stack.sort.get(lang),
                            );
                            ui.add_space(2.0);
                            egui::CollapsingHeader::new(
                                RichText::new(lang.text("传输语法 UID", "Transfer Syntax UID"))
                                    .font(FontId::proportional(12.5))
                                    .color(p.text_secondary),
                            )
                            .show(ui, |ui| {
                                for syntax in &series.syntaxes {
                                    ui.label(
                                        RichText::new(syntax.as_ref())
                                            .font(FontId::monospace(11.5))
                                            .color(p.text_secondary),
                                    );
                                }
                            });
                            if exam.catalog.skipped > 0 {
                                egui::CollapsingHeader::new(
                                    RichText::new(match lang {
                                        Language::Chinese => {
                                            format!("跳过 {} 个目录项", exam.catalog.skipped)
                                        }
                                        Language::English => {
                                            format!("Skipped items ({})", exam.catalog.skipped)
                                        }
                                    })
                                    .font(FontId::proportional(12.5))
                                    .color(p.text_secondary),
                                )
                                .show(ui, |ui| {
                                    for warning in &exam.catalog.warnings {
                                        ui.label(
                                            RichText::new(warning.get(lang))
                                                .font(FontId::proportional(12.0))
                                                .color(p.text_muted),
                                        );
                                    }
                                });
                            }
                            if let (Some(frame), Some(window)) = (&exam.frame, &mut exam.window) {
                                theme::section_divider(ui, p);
                                theme::section_title(ui, p, lang.text("灰阶显示", "Windowing"));
                                let window_label = frame
                                    .windows
                                    .iter()
                                    .find(|(_, w)| w == window)
                                    .map_or(lang.text("自定义", "Custom"), |(name, _)| {
                                        name.get(lang)
                                    });
                                egui::ComboBox::from_id_salt("dicom window")
                                    .width(ui.available_width())
                                    .selected_text(window_label)
                                    .show_ui(ui, |ui| {
                                        for (label, preset) in &frame.windows {
                                            if theme::selectable_row(
                                                ui,
                                                p,
                                                *window == *preset,
                                                label.get(lang),
                                            )
                                            .clicked()
                                            {
                                                *window = *preset;
                                            }
                                        }
                                        theme::section_divider(ui, p);
                                        if theme::selectable_row(
                                            ui,
                                            p,
                                            false,
                                            lang.text("重置显示", "Reset to default"),
                                        )
                                        .clicked()
                                        {
                                            *window = frame.default_window;
                                            exam.inverted = false;
                                        }
                                    });
                                ui.add_space(4.0);
                                let step = (window.width * 0.005).clamp(0.05, 1000.0);
                                ui.add_enabled_ui(window.function != VoiFunction::Lookup, |ui| {
                                    theme::control_row(
                                        ui,
                                        p,
                                        lang.text("窗位", "Window level"),
                                        |ui| {
                                            ui.add_sized(
                                                [108.0, 26.0],
                                                egui::DragValue::new(&mut window.center)
                                                    .speed(step)
                                                    .max_decimals(3),
                                            );
                                        },
                                    );
                                    theme::control_row(
                                        ui,
                                        p,
                                        lang.text("窗宽", "Window width"),
                                        |ui| {
                                            let min = if window.function == VoiFunction::Linear {
                                                1.0
                                            } else {
                                                0.001
                                            };
                                            ui.add_sized(
                                                [108.0, 26.0],
                                                egui::DragValue::new(&mut window.width)
                                                    .speed(step)
                                                    .range(min..=f32::MAX)
                                                    .max_decimals(3),
                                            );
                                        },
                                    );
                                });
                                if let Some(units) = &frame.units {
                                    theme::kv_row(
                                        ui,
                                        p,
                                        lang.text("单位", "Units"),
                                        RichText::new(units)
                                            .font(FontId::proportional(12.5))
                                            .color(p.text_primary),
                                    );
                                }
                                ui.add_space(2.0);
                                theme::toggle_switch(
                                    ui,
                                    p,
                                    &mut exam.inverted,
                                    lang.text("反相", "Invert grayscale"),
                                );
                                theme::section_divider(ui, p);
                                theme::kv_row(
                                    ui,
                                    p,
                                    lang.text("图像尺寸", "Dimensions"),
                                    RichText::new(format!("{} × {} px", frame.width, frame.height))
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_primary),
                                );
                                theme::kv_row(
                                    ui,
                                    p,
                                    lang.text("存储位深", "Stored bit depth"),
                                    RichText::new(format!(
                                        "{} bit · {}",
                                        frame.bits,
                                        if frame.signed {
                                            lang.text("有符号", "signed")
                                        } else {
                                            lang.text("无符号", "unsigned")
                                        }
                                    ))
                                    .font(FontId::proportional(12.5))
                                    .color(p.text_primary),
                                );
                            }
                        }
                        Content::Empty => {}
                    });
            });
        if let Some(selection) = selected {
            self.request_frame(selection, 0, true);
        }
        if let Some(name) = image {
            self.show_associated(name);
        }
    }

    fn canvas(&mut self, ctx: &Context, actual_size: bool) {
        let lang = self.language;
        let p = self.theme.palette();
        let mut step = 0;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.canvas_bg))
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                if !rect.is_positive() {
                    return;
                }
                let painter = ui.painter_at(rect);
                let mut draw_scale = None;
                let size = match &self.content {
                    Content::Raster(view) => Some(view.size()),
                    Content::Slide(slide) => {
                        if let Some((_, [w, h])) = slide.associated.as_ref() {
                            Some([f64::from(*w), f64::from(*h)])
                        } else if slide.associated_name.is_some() {
                            None
                        } else {
                            let base = slide.info.levels[0];
                            draw_scale = slide.info.mpp.map(|m| m[0]);
                            Some([base.width.into(), base.height.into()])
                        }
                    }
                    Content::Exam(exam) => exam.frame.as_ref().map(|frame| {
                        let factor = exam
                            .displayed_index
                            .and_then(|i| exam.selection.stack(&exam.catalog).frames[i].spacing)
                            .map_or(1.0, |[row, col]| (row / col).clamp(0.01, 100.0));
                        [frame.width.into(), f64::from(frame.height) * factor]
                    }),
                    Content::Empty => None,
                };
                if matches!(&self.content, Content::Empty) {
                    let center = rect.center();
                    let title = if self.loading {
                        lang.text("正在打开影像", "Opening image…")
                    } else if self.error.is_some() {
                        lang.text("无法打开影像", "Couldn’t open image")
                    } else {
                        lang.text("拖放影像到此处", "Drop an image here")
                    };
                    painter.text(
                        center - vec2(0.0, 14.0),
                        Align2::CENTER_CENTER,
                        title,
                        FontId::proportional(22.0),
                        p.text_primary,
                    );
                    let detail = if self.loading {
                        lang.text("正在读取本地文件", "Reading local files…")
                    } else if self.error.is_some() {
                        lang.text("详情见窗口底部", "See the status bar for details.")
                    } else {
                        lang.text(
                            "支持 JPEG、PNG、WebP、全片切片与 DICOM",
                            "Open JPEG, PNG, WebP, whole slides or DICOM.",
                        )
                    };
                    painter.text(
                        center + vec2(0.0, 18.0),
                        Align2::CENTER_CENTER,
                        detail,
                        FontId::proportional(13.5),
                        p.text_secondary,
                    );
                    return;
                }
                let (scroll, pinch, modifiers) =
                    ctx.input(|i| (i.raw_scroll_delta.y, i.zoom_delta(), i.modifiers));
                let on_canvas = response.hovered();
                let zoom_scroll = !matches!(&self.content, Content::Exam(_))
                    || modifiers.shift
                    || modifiers.command;
                if let Some(size) = size {
                    if self.camera.auto_fit {
                        self.camera.fit(rect, size);
                    }
                    if actual_size {
                        self.camera.actual_size(ctx.pixels_per_point(), rect, size);
                    }
                    if response.double_clicked() {
                        self.camera.fit(rect, size);
                    }
                    if response.dragged_by(egui::PointerButton::Primary)
                        || response.dragged_by(egui::PointerButton::Middle)
                    {
                        self.camera.translate(response.drag_delta(), size, rect);
                    }
                    if on_canvas && (pinch != 1.0 || (scroll != 0.0 && zoom_scroll)) {
                        let anchor = response.hover_pos().unwrap_or(rect.center());
                        let factor = if pinch != 1.0 {
                            f64::from(pinch)
                        } else {
                            (f64::from(scroll) / 140.0).clamp(-1.2, 1.2).exp()
                        };
                        self.camera.zoom(factor, anchor, rect, size);
                    }
                }
                match &mut self.content {
                    Content::Raster(view) => {
                        view.draw(&painter, &response, &self.camera, rect, lang)
                    }
                    Content::Slide(slide) => {
                        if let (Some((image, _)), Some([w, h])) = (&slide.associated, size) {
                            render::paint_texture(
                                &painter,
                                image,
                                self.camera.project(rect, [0.0, 0.0, w, h]),
                            );
                        } else if slide.associated_name.is_none() {
                            let old_level = slide.canvas.displayed_level;
                            let wanted = slide.canvas.draw(
                                &painter,
                                &self.camera,
                                rect,
                                &slide.info,
                                ctx.pixels_per_point(),
                            );
                            let geometry_changed =
                                slide.navigator.update(self.camera.visible(rect));
                            if self.info
                                && (geometry_changed
                                    || old_level != slide.canvas.displayed_level
                                    || wanted.first().map(|t| t.level)
                                        != slide.requested.first().map(|t| t.level))
                            {
                                ctx.request_repaint();
                            }
                            if wanted != slide.requested {
                                let tiles = wanted
                                    .iter()
                                    .copied()
                                    .filter(|tile| slide.canvas.missing(tile))
                                    .collect();
                                self.ticket = self.worker.plan(Plan::Tiles(tiles));
                                slide.requested = wanted;
                            }
                        }
                        if let Some(mpp) = draw_scale {
                            scale_bar(&painter, rect, mpp / self.camera.pixel_scale(), p);
                        }
                    }
                    Content::Exam(exam) => {
                        if on_canvas && !zoom_scroll && pinch == 1.0 && scroll != 0.0 {
                            if exam.scroll * scroll < 0.0 {
                                exam.scroll = 0.0;
                            }
                            exam.scroll += scroll;
                            if exam.scroll.abs() >= 18.0 {
                                step = -(exam.scroll / 35.0).abs().clamp(1.0, 6.0).floor() as i32
                                    * exam.scroll.signum() as i32;
                                exam.scroll = 0.0;
                            }
                        }
                        if let (Some([w, h]), Some(frame), Some(texture), Some(window)) =
                            (size, &exam.frame, &exam.texture, &mut exam.window)
                        {
                            if response.dragged_by(egui::PointerButton::Secondary) {
                                if window.function == VoiFunction::Lookup {
                                    *window = frame.default_window;
                                    window.function = VoiFunction::LinearExact;
                                }
                                let delta = response.drag_delta();
                                let rate = (window.width * 0.005).clamp(0.05, 1000.0);
                                window.width = (window.width + delta.x * rate).clamp(1.0, f32::MAX);
                                window.center =
                                    (window.center - delta.y * rate).clamp(-f32::MAX, f32::MAX);
                            }
                            let image = self.camera.project(rect, [0.0, 0.0, w, h]);
                            self.gpu.paint(
                                &painter,
                                rect,
                                image,
                                texture,
                                *window,
                                frame.invert ^ exam.inverted,
                            );
                            if let Some(labels) = exam.displayed_index.and_then(|i| {
                                exam.selection.stack(&exam.catalog).frames[i]
                                    .orientation
                                    .as_ref()
                            }) {
                                orientation(&painter, rect, labels, p);
                            }
                        }
                    }
                    Content::Empty => {}
                }
            });
        if step != 0 {
            self.step(step);
        }
    }
}

impl eframe::App for Viewer {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        let path = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        if let Some(path) = path {
            self.set_source(Some(path));
        }
        if !ctx.wants_keyboard_input() {
            let (open, folder, fit, next, previous) = ctx.input(|i| {
                (
                    i.key_pressed(Key::O) && i.modifiers.command,
                    i.modifiers.shift,
                    i.key_pressed(Key::F),
                    i.key_pressed(Key::PageDown) || i.key_pressed(Key::ArrowDown),
                    i.key_pressed(Key::PageUp) || i.key_pressed(Key::ArrowUp),
                )
            });
            if open {
                self.open_dialog(folder);
            }
            if fit {
                self.camera.auto_fit = true;
            }
            if next {
                self.step(1);
            }
            if previous {
                self.step(-1);
            }
        }
        let actual_size = self.toolbar(ctx);
        self.status(ctx);
        self.sidebar(ctx);
        self.canvas(ctx, actual_size);
    }
}

fn orientation(
    painter: &egui::Painter,
    rect: Rect,
    [left, right, top, bottom]: &[String; 4],
    p: Palette,
) {
    for (pos, alignment, label) in [
        (
            pos2(rect.left() + 12.0, rect.center().y),
            Align2::LEFT_CENTER,
            left,
        ),
        (
            pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            right,
        ),
        (
            pos2(rect.center().x, rect.top() + 12.0),
            Align2::CENTER_TOP,
            top,
        ),
        (
            pos2(rect.center().x, rect.bottom() - 12.0),
            Align2::CENTER_BOTTOM,
            bottom,
        ),
    ] {
        let font = FontId::monospace(13.0);
        let layout = painter.layout_no_wrap(label.clone(), font.clone(), p.overlay_accent);
        let label_rect = alignment.anchor_size(pos, layout.size());
        painter.rect_filled(
            label_rect.expand2(vec2(6.0, 3.0)),
            CornerRadius::same(4),
            p.overlay_bg,
        );
        painter.text(pos, alignment, label, font, p.overlay_accent);
    }
}

fn scale_bar(painter: &egui::Painter, rect: Rect, units_per_point: f64, p: Palette) {
    let desired = 105.0 * units_per_point;
    let order = 10.0_f64.powf(desired.log10().floor());
    let value = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|n| n * order)
        .take_while(|n| *n <= desired)
        .last()
        .unwrap_or(order);
    let width = (value / units_per_point) as f32;
    if !width.is_finite() || width <= 0.0 {
        return;
    }
    let text = if value >= 1000.0 {
        format!("{} mm", value / 1000.0)
    } else {
        format!("{value} μm")
    };
    let start = rect.left_bottom() + vec2(16.0, -22.0);
    let end = start + vec2(width, 0.0);
    painter.rect_filled(
        Rect::from_min_max(start - vec2(8.0, 23.0), end + vec2(24.0, 9.0)),
        CornerRadius::same(5),
        p.overlay_bg,
    );
    let stroke = Stroke::new(1.5_f32, p.overlay_text);
    painter.line_segment([start, end], stroke);
    for tick in [start, end] {
        painter.line_segment([tick - vec2(0.0, 3.0), tick + vec2(0.0, 3.0)], stroke);
    }
    painter.text(
        start - vec2(0.0, 6.0),
        Align2::LEFT_BOTTOM,
        text,
        FontId::proportional(12.0),
        p.overlay_text,
    );
}
