#[cfg(not(target_os = "macos"))]
use crate::source::WSI_EXTENSIONS;
use crate::{
    dicom::{Catalog, GrayFrame, VoiFunction, Window},
    i18n::{Language, Text},
    render::{self, Camera, GrayGpu, GrayTexture, SlideCanvas},
    source::{Event, Plan, Selection, Ticket, Worker},
    theme::{self, Icon, Palette, ThemeMode, ZoomAction},
    wsi,
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, FontId, Key, Rect, RichText, Sense,
    Stroke, pos2, vec2,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use crate::navigator;

struct SlideView {
    navigator: navigator::Navigator,
    info: wsi::Info,
    canvas: SlideCanvas,
    requested: Vec<wsi::Tile>,
    associated_name: Option<String>,
    associated: Option<(egui::TextureHandle, [u32; 2])>,
    thumbnails: HashMap<String, egui::TextureHandle>,
}

struct ExamView {
    catalog: Arc<Catalog>,
    selection: Selection,
    index: usize,
    displayed_index: Option<usize>,
    frame: Option<Arc<GrayFrame>>,
    texture: Option<GrayTexture>,
    color: Option<egui::TextureHandle>,
    window: Option<Window>,
    inverted: bool,
    scroll: f32,
}

impl ExamView {
    fn clear_image(&mut self) {
        self.displayed_index = None;
        self.color = None;
        self.texture = None;
        self.frame = None;
    }
}

enum Content {
    Raster(Box<crate::raster::View>),
    Empty,
    Slide(Box<SlideView>),
    Exam(Box<ExamView>),
}

pub struct Viewer {
    desk: Option<crate::workstation::Desk>,
    desk_open: bool,
    desk_scroll: f32,
    render_state: eframe::egui_wgpu::RenderState,
    cine: crate::workstation::cine::Cine,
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
    logo: egui::TextureHandle,
    recent: Vec<PathBuf>,
    file_size: Option<u64>,
    /// Image coordinates under the pointer, refreshed by the canvas each frame.
    hover: Option<[f64; 2]>,
    pending_zoom: Option<ZoomAction>,
    grid: crate::grid::ReferenceGrid,
    nav_collapsed: bool,
    toast: Option<(String, Instant)>,
    last_error: String,
    wheel_zoom: bool,
}

const RECENT_LIMIT: usize = 8;

/// Trim transparent padding around the full Viewer icon, including the magnifier.
fn toolbar_logo() -> image::RgbaImage {
    let Ok(icon) = image::load_from_memory(include_bytes!("../assets/bitpath.png")) else {
        return image::RgbaImage::new(1, 1);
    };
    let icon = icon.into_rgba8();
    let (w, h) = icon.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, px) in icon.enumerate_pixels() {
        if px.0[3] > 160 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return icon;
    }
    let side = (x1 - x0).max(y1 - y0) + 1;
    image::imageops::crop_imm(&icon, x0, y0, side.min(w - x0), side.min(h - y0)).to_image()
}

fn recent_store() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/BitPath Viewer")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?).join("BitPath Viewer")
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?
            .join("bitpath-viewer")
    };
    Some(base.join("recent.txt"))
}

fn wheel_store() -> Option<PathBuf> {
    Some(recent_store()?.with_file_name("wheel-mode.txt"))
}

fn load_wheel_zoom() -> bool {
    wheel_store()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| s.trim() == "zoom")
}

fn save_wheel_zoom(zoom: bool) {
    if let Some(path) = wheel_store() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, if zoom { "zoom" } else { "slice" });
    }
}

fn zooms_on_scroll(multi: bool, preference: bool, shift: bool) -> bool {
    !multi || (preference ^ shift)
}

fn wheel_steps(accumulated: &mut f32, delta: f32) -> i32 {
    if *accumulated * delta < 0.0 {
        *accumulated = 0.0;
    }
    *accumulated += delta;
    let steps = (*accumulated / 35.0).trunc().clamp(-6.0, 6.0) as i32;
    *accumulated -= steps as f32 * 35.0;
    -steps
}

fn load_recent() -> Vec<PathBuf> {
    recent_store()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|text| {
            text.lines()
                .map(PathBuf::from)
                .filter(|p| p.exists())
                .take(RECENT_LIMIT)
                .collect()
        })
        .unwrap_or_default()
}

fn save_recent(list: &[PathBuf]) {
    if let Some(file) = recent_store() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text: Vec<String> = list.iter().map(|p| p.display().to_string()).collect();
        let _ = std::fs::write(file, text.join("\n"));
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn human_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.0} KB", (b / 1024.0).max(1.0))
    }
}

enum OpenAction {
    File,
    Folder,
    Recent(PathBuf),
    ClearRecent,
    Close,
}

impl Viewer {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let theme = ThemeMode::Night;
        theme::install_fonts(ctx);
        theme::apply_theme(ctx, theme);
        let mut app = Self {
            desk: None,
            desk_open: false,
            desk_scroll: 0.0,
            render_state: cc.wgpu_render_state.clone().expect("wgpu required"),
            cine: Default::default(),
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
            logo: render::texture(ctx, "bitpath logo", &toolbar_logo()),
            recent: load_recent(),
            file_size: None,
            hover: None,
            pending_zoom: None,
            grid: Default::default(),
            nav_collapsed: false,
            toast: None,
            last_error: String::new(),
            wheel_zoom: load_wheel_zoom(),
        };
        if let Some(path) = start {
            app.set_source(Some(path));
        }
        app
    }

    fn set_source(&mut self, path: Option<PathBuf>) {
        self.desk = None;
        self.desk_open = false;
        self.desk_scroll = 0.0;
        self.cine = Default::default();
        self.ticket = self.worker.set_source(path.clone());
        self.content = Content::Empty;
        self.camera = Camera::default();
        self.loading = path.is_some();
        self.file_size = path
            .as_ref()
            .and_then(|p| p.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len());
        if let Some(p) = &path {
            self.recent.retain(|r| r != p);
            self.recent.insert(0, p.clone());
            self.recent.truncate(RECENT_LIMIT);
            save_recent(&self.recent);
        }
        self.path = path;
        self.error = None;
        self.hover = None;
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
                Event::RasterRows(strip, budget) if ticket == self.ticket => {
                    if !matches!(self.content, Content::Raster(_)) {
                        self.content = Content::Raster(Box::new(crate::raster::View::start(
                            ctx, &strip, budget,
                        )));
                    }
                    if let Content::Raster(view) = &mut self.content {
                        view.receive(strip);
                    }
                }
                Event::RasterTiles(batch) if ticket == self.ticket => {
                    if let Content::Raster(view) = &mut self.content {
                        view.tiles(ctx, batch);
                    }
                }
                Event::Raster(image) if ticket == self.ticket => {
                    if let Content::Raster(view) = &mut self.content {
                        view.finish(image);
                    } else {
                        self.content = Content::Raster(Box::new(crate::raster::View::new(image)));
                    }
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
                        thumbnails: HashMap::new(),
                    }));
                }
                Event::Exam(catalog) => {
                    let selection = catalog.studies[0]
                        .series
                        .iter()
                        .position(|s| !s.stacks[0].is_reference)
                        .map(|series| Selection {
                            series,
                            ..Default::default()
                        })
                        .unwrap_or_default();
                    self.content = Content::Exam(Box::new(ExamView {
                        catalog,
                        selection,
                        index: 0,
                        displayed_index: None,
                        frame: None,
                        texture: None,
                        color: None,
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
                Event::Frame {
                    selection,
                    index,
                    data,
                } if ticket == self.ticket => {
                    self.loading = false;
                    if let Content::Exam(exam) = &mut self.content {
                        exam.selection = selection;
                        exam.index = index;
                        exam.clear_image();
                        let data = match data {
                            crate::dicom::DisplayFrame::Color(image) => {
                                exam.color = Some(render::texture(ctx, "DICOM RGB", &image));
                                exam.displayed_index = Some(index);
                                exam.window = None;
                                continue;
                            }
                            crate::dicom::DisplayFrame::Gray(frame) => frame,
                        };
                        match self.gpu.upload(&data) {
                            Ok(texture) => {
                                exam.displayed_index = Some(index);
                                if exam.window.is_none()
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
                Event::Thumbnail(name, image) => {
                    if let Content::Slide(slide) = &mut self.content {
                        let texture = render::texture(ctx, &name, &image);
                        slide.thumbnails.insert(name, texture);
                    }
                }
                Event::FrameFailure {
                    selection,
                    index,
                    error,
                } if ticket == self.ticket => {
                    if let Content::Exam(exam) = &mut self.content {
                        exam.selection = selection;
                        exam.index = index;
                        exam.clear_image();
                    }
                    self.loading = false;
                    self.error = Some(error);
                }
                Event::Failure(error) if ticket == self.ticket => {
                    self.loading = false;
                    self.error = Some(match &mut self.content {
                        Content::Raster(view) if ticket.view != 0 => {
                            view.detail_failed(error);
                            anyhow::Error::msg(Text::pair(
                                "无法加载原图细节，仅显示预览",
                                "Couldn’t load image details. Showing the preview only.",
                            ))
                        }
                        Content::Raster(_) => {
                            // A failed initial decode may have sent only part of the preview.
                            self.content = Content::Empty;
                            error
                        }
                        _ => error,
                    });
                }
                _ => {}
            }
        }
    }

    fn request_frame(&mut self, selection: Selection, index: usize, reset: bool) {
        self.cine.play = false;
        let Content::Exam(exam) = &mut self.content else {
            return;
        };
        if reset {
            exam.clear_image();
            exam.window = None;
            exam.inverted = false;
            exam.scroll = 0.0;
            self.camera.auto_fit = true;
        }
        // Keep the displayed phase and its geometry together until the new frame arrives.
        if reset || exam.selection == selection {
            exam.selection = selection;
            exam.index = index;
        }
        self.ticket = self.worker.plan(Plan::Frame {
            selection,
            index,
            first_available: reset && !selection.stack(&exam.catalog).is_reference,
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

    fn open_action(&mut self, action: OpenAction) {
        match action {
            OpenAction::File => self.open_dialog(false),
            OpenAction::Folder => self.open_dialog(true),
            OpenAction::Recent(path) => self.set_source(Some(path)),
            OpenAction::ClearRecent => {
                self.recent.clear();
                save_recent(&self.recent);
            }
            OpenAction::Close => self.set_source(None),
        }
    }

    /// Items of the Open menu, shared by the toolbar and the empty canvas.
    fn open_menu(&self, ui: &mut egui::Ui, p: Palette) -> Option<OpenAction> {
        let lang = self.language;
        let cmd = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        let mut action = None;
        ui.set_min_width(260.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        if theme::menu_item(
            ui,
            p,
            Some(Icon::File),
            lang.text("打开文件…", "Open File…"),
            &format!("{cmd}O"),
        )
        .on_hover_text(format!(
            "JPEG / PNG / WebP / DICOM / {}",
            crate::source::WSI_EXTENSIONS.join(" / ")
        ))
        .clicked()
        {
            action = Some(OpenAction::File);
        }
        if theme::menu_item(
            ui,
            p,
            Some(Icon::Folder),
            lang.text("打开 DICOM 文件夹…", "Open DICOM Folder…"),
            &format!("⇧{cmd}O"),
        )
        .clicked()
        {
            action = Some(OpenAction::Folder);
        }
        if !self.recent.is_empty() {
            theme::section_divider(ui, p);
            ui.add_space(2.0);
            ui.label(
                RichText::new(lang.text("最近打开", "Recent"))
                    .size(11.0)
                    .color(p.text_muted),
            );
            for path in &self.recent {
                let parent = path.parent().map(file_name).unwrap_or_default();
                if theme::menu_item(ui, p, Some(Icon::Clock), &file_name(path), &parent)
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    action = Some(OpenAction::Recent(path.clone()));
                }
            }
            if theme::menu_item(ui, p, None, lang.text("清除记录", "Clear Recent"), "").clicked()
            {
                action = Some(OpenAction::ClearRecent);
            }
        }
        if self.path.is_some() {
            theme::section_divider(ui, p);
            if theme::menu_item(
                ui,
                p,
                Some(Icon::Close),
                lang.text("关闭当前影像", "Close Image"),
                "",
            )
            .clicked()
            {
                action = Some(OpenAction::Close);
            }
        }
        if action.is_some() {
            ui.close();
        }
        action
    }

    fn badge_text(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        if matches!(self.content, Content::Exam(_)) || path.is_dir() {
            return Some("DICOM".into());
        }
        path.extension()
            .map(|e| e.to_string_lossy().to_ascii_uppercase())
    }

    fn set_exam_mode(&mut self, ctx: &Context, target: Option<crate::workstation::Mode>) {
        use crate::workstation::{Desk, Mode};
        let Some(mode) = target else {
            if !self.desk_open {
                return;
            }
            self.desk_open = false;
            self.cine.play = false;
            let sync = match (&self.content, self.desk.as_mut()) {
                (Content::Exam(exam), Some(desk)) => desk.original().map(|(sel, index)| {
                    (
                        sel,
                        index,
                        sel != exam.selection,
                        exam.displayed_index != Some(index) || sel != exam.selection,
                    )
                }),
                _ => None,
            };
            if let Some((sel, index, reset, changed)) = sync
                && changed
            {
                self.request_frame(sel, index, reset);
            }
            return;
        };
        let Content::Exam(exam) = &self.content else {
            return;
        };
        if mode == Mode::Compare && !Desk::can_compare(&exam.catalog, exam.selection) {
            return;
        }
        if matches!(mode, Mode::Mpr | Mode::ThreeD)
            && !Desk::can_reconstruct(&exam.catalog, exam.selection)
        {
            return;
        }
        self.cine.play = false;
        let index = exam.displayed_index.unwrap_or(exam.index);
        if let Some(desk) = self.desk.as_mut().filter(|d| d.same_study(&exam.catalog)) {
            if self.desk_open {
                desk.set_mode(mode);
            } else {
                desk.retarget(ctx, exam.selection, index, mode);
            }
        } else {
            let mut desk = Desk::new(
                self.render_state.clone(),
                ctx,
                exam.catalog.clone(),
                exam.selection,
                index,
            );
            desk.set_mode(mode);
            self.desk = Some(desk);
        }
        self.desk_open = true;
    }

    fn toolbar(&mut self, ctx: &Context) {
        let lang = self.language;
        let p = self.theme.palette();
        let mac = cfg!(target_os = "macos");
        // In macOS full screen the traffic lights are hidden; they only reappear on an overlay
        // title bar that slides down when the pointer reaches the top edge. The toolbar then
        // owns the full width and stops acting as a title bar.
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let title_bar = mac && !fullscreen;
        let mut theme_changed = false;
        let mut action = None;
        egui::TopBottomPanel::top("toolbar")
            // macOS draws the traffic lights centered 16 pt below the top edge and they cannot be
            // moved, so the merged toolbar is 32 pt tall to share that center line.
            .exact_height(if mac { 32.0 } else { 44.0 })
            .frame(theme::toolbar_frame(p))
            .show(ctx, |ui| {
                let bar = ui.max_rect();
                // The toolbar doubles as the macOS title bar: drag to move, double-click to zoom.
                if title_bar {
                    let title =
                        ui.interact(bar, ui.id().with("title bar"), Sense::click_and_drag());
                    if title.drag_started_by(egui::PointerButton::Primary) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if title.double_clicked() {
                        let zoomed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!zoomed));
                    }
                }
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if title_bar {
                        // Clear the traffic lights (they end ~70 pt from the window edge).
                        ui.add_space(72.0);
                    }
                    let (logo, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    theme::rounded_image(ui.painter(), self.logo.id(), logo, 5);
                    ui.add_space(4.0);
                    let open = theme::text_button(
                        ui,
                        p,
                        Some(Icon::Folder),
                        lang.text("打开", "Open"),
                        theme::ButtonKind::Ghost,
                        true,
                    );
                    egui::Popup::menu(&open).show(|ui| {
                        action = self.open_menu(ui, p);
                    });
                    let mut mode_choice = None;
                    if let Content::Exam(exam) = &self.content {
                        use crate::workstation::{Desk, Mode};
                        ui.add_space(2.0);
                        theme::toolbar_divider(ui, p);
                        ui.add_space(2.0);
                        let can_recon = Desk::can_reconstruct(&exam.catalog, exam.selection);
                        let reference_hint =
                            exam.selection.stack(&exam.catalog).is_reference.then(|| {
                                lang.text(
                                    "参考图仅供二维浏览",
                                    "Reference images open in the original view",
                                )
                            });
                        let reason = reference_hint.or_else(|| {
                            (!can_recon).then(|| {
                                lang.text(
                                    "当前检查无可三维重建的序列",
                                    "No reconstructable series in this study",
                                )
                            })
                        });
                        let selected = match self.desk.as_ref().filter(|_| self.desk_open) {
                            None => 0,
                            Some(d) => match d.mode() {
                                Mode::Mpr => 1,
                                Mode::Compare => 2,
                                Mode::ThreeD => 3,
                            },
                        };
                        let items = [
                            (lang.text("原片", "Original"), None),
                            (lang.text("三平面", "MPR"), reason),
                            (
                                lang.text("对照", "Compare"),
                                reference_hint.or_else(|| {
                                    (!Desk::can_compare(&exam.catalog, exam.selection)).then(|| {
                                        lang.text(
                                            "对照需要至少两幅可用的灰阶影像",
                                            "Comparison requires at least two grayscale images",
                                        )
                                    })
                                }),
                            ),
                            (lang.text("三维", "3D"), reason),
                        ];
                        if let Some(idx) = theme::segmented(ui, p, &items, selected) {
                            mode_choice = Some(match idx {
                                1 => Some(Mode::Mpr),
                                2 => Some(Mode::Compare),
                                3 => Some(Mode::ThreeD),
                                _ => None,
                            });
                        }
                    }
                    let left_end = ui.min_rect().right();

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        theme_changed =
                            theme::toolbar_preferences(ui, &mut self.language, &mut self.theme, p)
                                .0;
                        ui.add_space(6.0);
                        theme::toolbar_divider(ui, p);
                        ui.add_space(6.0);
                        let has_image = !matches!(self.content, Content::Empty);
                        ui.add_enabled_ui(has_image, |ui| {
                            if theme::icon_button(
                                ui,
                                p,
                                Icon::RightPanel,
                                lang.text("信息面板    I", "Info panel    I"),
                                self.info && has_image,
                            )
                            .clicked()
                            {
                                self.info = !self.info;
                            }
                        });
                        let right_start = ui.min_rect().left();
                        if let Some(path) = &self.path {
                            self.title(ui, p, path, bar, left_end + 16.0, right_start - 16.0);
                        }
                    });
                    if let Some(target) = mode_choice {
                        self.set_exam_mode(ctx, target);
                    }
                });
            });
        if theme_changed {
            theme::apply_theme(ctx, self.theme);
        }
        if let Some(action) = action {
            self.open_action(action);
        }
    }

    /// Document title centered in the window: file name plus a format badge.
    fn title(&self, ui: &egui::Ui, p: Palette, path: &Path, bar: Rect, left: f32, right: f32) {
        if right - left < 80.0 {
            return;
        }
        let painter = ui.painter();
        let font = FontId::proportional(13.0);
        let badge = self.badge_text();
        let badge_font = FontId::proportional(10.5);
        let badge_w = badge.as_ref().map_or(0.0, |b| {
            painter
                .layout_no_wrap(b.clone(), badge_font.clone(), p.text_secondary)
                .size()
                .x
                + 12.0
        });
        let gap = if badge.is_some() { 8.0 } else { 0.0 };
        let name = theme::middle_ellipsis(
            painter,
            &file_name(path),
            &font,
            right - left - badge_w - gap,
        );
        let name_w = painter
            .layout_no_wrap(name.clone(), font.clone(), p.text_primary)
            .size()
            .x;
        let total = name_w + gap + badge_w;
        let x = (bar.center().x - total * 0.5).clamp(left, (right - total).max(left));
        let row = Rect::from_min_max(pos2(x, bar.top()), pos2(x + total, bar.bottom()));
        theme::optical_text(painter, row, Some(x), name, font, p.text_primary);
        if let Some(b) = badge {
            let r = Rect::from_center_size(
                pos2(x + name_w + gap + badge_w * 0.5, bar.center().y),
                vec2(badge_w, 18.0),
            );
            painter.rect_filled(r, 5.0, p.surface_control);
            theme::optical_text(painter, r, None, b, badge_font, p.text_secondary);
        }
        ui.interact(row, ui.id().with("document title"), Sense::hover())
            .on_hover_text(path.display().to_string());
    }

    fn status(&mut self, ctx: &Context) {
        let p = self.theme.palette();
        egui::TopBottomPanel::bottom("status")
            .exact_height(26.0)
            .frame(theme::status_frame(p))
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                            .font(FontId::proportional(11.5))
                            .color(p.text_muted),
                    );
                    ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        self.status_details(ui, p);
                    });
                });
            });
    }

    fn show_loading_indicator(&self) -> bool {
        if self.desk_open
            && let Some(desk) = &self.desk
        {
            return desk.busy() && !self.cine.play;
        }
        self.loading
            && !(self.cine.play
                && matches!(&self.content, Content::Exam(exam) if exam.displayed_index.is_some()))
    }

    fn status_details(&mut self, ui: &mut egui::Ui, p: Palette) {
        let lang = self.language;
        let font = FontId::proportional(12.0);
        let mut first = true;
        let divider = |ui: &mut egui::Ui, first: &mut bool| {
            if !*first {
                let (r, _) = ui.allocate_exact_size(vec2(1.0, 12.0), Sense::hover());
                ui.painter().rect_filled(r, 0.0, p.border_subtle);
            }
            *first = false;
        };
        let item =
            |ui: &mut egui::Ui, first: &mut bool, text: String, color: Color32, font: &FontId| {
                divider(ui, first);
                ui.label(RichText::new(text).font(font.clone()).color(color));
            };
        if self.show_loading_indicator() {
            ui.add(egui::Spinner::new().size(12.0).color(p.accent));
            item(
                ui,
                &mut first,
                if self.desk_open {
                    lang.text("正在读取体数据…", "Loading volume…").into()
                } else {
                    lang.text("正在读取影像…", "Loading image…").into()
                },
                p.text_secondary,
                &font,
            );
        }
        if self.desk_open
            && let Some(desk) = &mut self.desk
        {
            if let Some((shown, total)) = desk.position()
                && total > 1
            {
                divider(ui, &mut first);
                let delta = self.cine.bar(ui, p, lang, total, false, !desk.busy());
                if delta != 0 && !desk.step(delta, self.cine.repeat() && self.cine.play) {
                    self.cine.play = false;
                }
                let spatial = desk.is_spatial();
                item(
                    ui,
                    &mut first,
                    slice_position_text(lang, shown, total, spatial),
                    p.text_secondary,
                    &FontId::monospace(12.0),
                );
                let (response, next) = theme::rail(ui, p, 100.0, shown as f32 / (total - 1) as f32);
                if let Some(t) = next {
                    self.cine.play = false;
                    desk.seek((t * (total - 1) as f32).round() as usize);
                }
                if response.hovered() {
                    let steps = slider_wheel_steps(ui, &mut self.desk_scroll);
                    if steps != 0 {
                        self.cine.play = false;
                        desk.step(steps, false);
                    }
                }
                divider(ui, &mut first);
                if wheel_mode_combo(ui, p, lang, &font, spatial, &mut self.wheel_zoom) {
                    self.desk_scroll = 0.0;
                    save_wheel_zoom(self.wheel_zoom);
                }
            }
            if let Some(sample) = desk.sample_text(lang) {
                item(
                    ui,
                    &mut first,
                    sample,
                    p.text_secondary,
                    &FontId::monospace(12.0),
                );
            }
            let hint = desk.hint(lang, self.wheel_zoom);
            divider(ui, &mut first);
            ui.add(egui::Label::new(RichText::new(hint).font(font).color(p.text_muted)).truncate())
                .on_hover_text(hint);
            return;
        }
        let mut requested_frame = None;
        let mut cine_frame = None;
        match &mut self.content {
            Content::Empty if !self.loading => item(
                ui,
                &mut first,
                lang.text("本地 · 只读", "Local files · Read-only").into(),
                p.text_muted,
                &font,
            ),
            Content::Slide(slide) => {
                let base = slide.info.levels[0];
                if let Some([x, y]) = self.hover.filter(|[x, y]| {
                    *x >= 0.0
                        && *y >= 0.0
                        && *x < f64::from(base.width)
                        && *y < f64::from(base.height)
                }) && slide.associated_name.is_none()
                {
                    let text = match slide.info.mpp {
                        Some([mx, my]) => {
                            format!("X {:.1}  Y {:.1} μm", x * mx, y * my)
                        }
                        None => format!("X {x:.0}  Y {y:.0} px"),
                    };
                    item(ui, &mut first, text, p.text_secondary, &font);
                }
                if let Some(level) = slide.canvas.displayed_level
                    && slide.associated_name.is_none()
                {
                    let l = slide.info.levels[level];
                    item(
                        ui,
                        &mut first,
                        format!(
                            "{} L{level} / {}  ·  {} × {}",
                            lang.text("层级", "Level"),
                            slide.info.levels.len(),
                            l.width,
                            l.height
                        ),
                        p.text_muted,
                        &font,
                    );
                }
            }
            Content::Raster(view) => {
                if !self.loading && view.preview_only() {
                    item(
                        ui,
                        &mut first,
                        lang.text("仅预览", "Preview only").into(),
                        p.accent_text,
                        &font,
                    );
                }
                let [w, h] = view.size();
                if let Some([x, y]) = self
                    .hover
                    .filter(|[x, y]| *x >= 0.0 && *y >= 0.0 && *x < w && *y < h)
                {
                    item(
                        ui,
                        &mut first,
                        format!("X {}  Y {} px", x as u32, y as u32),
                        p.text_secondary,
                        &font,
                    );
                }
            }
            Content::Exam(exam) => {
                let stack = exam.selection.stack(&exam.catalog);
                let total = stack.frames.len();
                let shown = exam.displayed_index.unwrap_or(exam.index);
                if total > 1 || stack.phase.is_some() {
                    divider(ui, &mut first);
                    cine_frame = self.cine.controls(
                        ui,
                        p,
                        lang,
                        &exam.catalog,
                        exam.selection,
                        shown,
                        !self.loading && self.error.is_none(),
                    );
                    if self.error.is_some() {
                        self.cine.play = false;
                    }
                }
                if total > 1 {
                    let spatial = stack.is_spatial();
                    item(
                        ui,
                        &mut first,
                        slice_position_text(lang, shown, total, spatial),
                        p.text_secondary,
                        &FontId::monospace(12.0),
                    );
                    let (response, next) =
                        theme::rail(ui, p, 100.0, shown as f32 / (total - 1) as f32);
                    if let Some(t) = next {
                        let index = (t * (total - 1) as f32).round() as usize;
                        requested_frame = Some((exam.selection, index));
                    }
                    if response.hovered() {
                        let steps = slider_wheel_steps(ui, &mut exam.scroll);
                        if steps != 0 {
                            requested_frame = Some((
                                exam.selection,
                                exam.index
                                    .saturating_add_signed(steps as isize)
                                    .min(total - 1),
                            ));
                        }
                    }
                    divider(ui, &mut first);
                    if wheel_mode_combo(ui, p, lang, &font, spatial, &mut self.wheel_zoom) {
                        exam.scroll = 0.0;
                        save_wheel_zoom(self.wheel_zoom);
                    }
                }
            }
            Content::Empty => {}
        }
        if let Some((sel, i)) = cine_frame {
            let play = self.cine.play;
            self.request_frame(sel, i, false);
            self.cine.play = play;
        }
        if let Some((selection, index)) = requested_frame
            && let Content::Exam(exam) = &self.content
        {
            self.cine.play = false;
            if index != exam.index {
                self.request_frame(selection, index, false);
            }
        }
        if let Some(size) = self.file_size {
            item(ui, &mut first, human_size(size), p.text_muted, &font);
        }
        if let Some(error) = &self.error {
            let error = lang.diagnostic(error);
            divider(ui, &mut first);
            ui.add(
                egui::Label::new(RichText::new(&error).font(font).color(p.error_text)).truncate(),
            )
            .on_hover_text(error);
        }
    }

    fn sidebar(&mut self, ctx: &Context) {
        let lang = self.language;
        let shown = self.info && !matches!(self.content, Content::Empty);
        let p = self.theme.palette();
        let mut selected = None;
        let mut image = None;
        egui::SidePanel::right("info")
            .frame(theme::sidebar_frame(p))
            .default_width(288.0)
            .width_range(240.0..=380.0)
            .show_animated(ctx, shown, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        if self.desk_open
                            && let Some(desk) = &mut self.desk
                        {
                            desk.sidebar(ui, p, lang);
                            return;
                        }
                        match &mut self.content {
                            Content::Raster(view) => view.sidebar(ui, &mut self.camera, lang, p),
                            Content::Slide(slide) => {
                                let base = slide.info.levels[0];
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(lang.text("全片切片", "Whole Slide Image"))
                                        .size(15.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.add_space(2.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                                    for part in slide
                                        .info
                                        .format
                                        .split(['·', '•', '/'])
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                    {
                                        theme::badge(ui, p, part);
                                    }
                                });
                                theme::section_title(ui, p, lang.text("属性", "Properties"));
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
                                    lang.text("金字塔层级", "Pyramid levels"),
                                    RichText::new(slide.info.levels.len().to_string())
                                        .font(FontId::proportional(12.5))
                                        .color(p.text_primary),
                                );
                                if let Some([x, y]) = slide.info.mpp {
                                    theme::kv_row(
                                        ui,
                                        p,
                                        lang.text("像素间距", "Pixel spacing"),
                                        RichText::new(if (x - y).abs() < 1e-6 {
                                            format!("{x:.4} μm")
                                        } else {
                                            format!("{x:.4} × {y:.4} μm")
                                        })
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
                                    theme::section_title(ui, p, lang.text("图像", "Images"));
                                    let mut entries = vec![(
                                        None,
                                        lang.text("全片", "Whole slide").to_owned(),
                                        slide
                                            .canvas
                                            .preview
                                            .as_ref()
                                            .map(|t| (t.id(), t.size_vec2())),
                                    )];
                                    for name in &slide.info.associated {
                                        let label = match name.as_str() {
                                            "label" => lang.text("标签", "Label"),
                                            "macro" => lang.text("宏观图", "Overview"),
                                            "preview" | "thumbnail" => {
                                                lang.text("缩略图", "Thumbnail")
                                            }
                                            _ => name,
                                        };
                                        entries.push((
                                            Some(name.clone()),
                                            label.to_owned(),
                                            slide
                                                .thumbnails
                                                .get(name)
                                                .map(|t| (t.id(), t.size_vec2())),
                                        ));
                                    }
                                    let gap = 8.0;
                                    let w = ((ui.available_width() - gap) * 0.5).floor();
                                    let photo_h = (w * 0.7).round();
                                    for pair in entries.chunks(2) {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = gap;
                                            for (name, label, texture) in pair {
                                                let selected = slide.associated_name == *name;
                                                if image_card(
                                                    ui, p, w, photo_h, label, *texture, selected,
                                                )
                                                .clicked()
                                                    && !selected
                                                {
                                                    image = Some(name.clone());
                                                }
                                            }
                                        });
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
                                            let same_series =
                                                active.study == si && active.series == se;
                                            if theme::selectable_row(ui, p, same_series, &label)
                                                .on_hover_text(&series.uid)
                                                .clicked()
                                                && !same_series
                                            {
                                                selected = Some(choice);
                                            }
                                            if same_series
                                                && (series.stacks.len() > 1
                                                    || series.stacks[0].is_reference)
                                            {
                                                ui.indent(&series.uid, |ui| {
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    for (st, stack) in
                                                        series.stacks.iter().enumerate()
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
                                let series =
                                    &exam.catalog.studies[active.study].series[active.series];
                                let stack = active.stack(&exam.catalog);
                                theme::section_divider(ui, p);
                                if stack.is_reference {
                                    if let Some(error) = &self.error {
                                        ui.colored_label(p.error_text, lang.diagnostic(error));
                                    } else if exam.color.is_some() {
                                        theme::kv_wrapped(
                                            ui,
                                            p,
                                            lang.text("像素格式", "Pixel format"),
                                            "RGB · 8 bit",
                                        );
                                    }
                                } else {
                                    theme::kv_wrapped(
                                        ui,
                                        p,
                                        lang.text("层序", "Slice order"),
                                        stack.sort.get(lang),
                                    );
                                }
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
                                if let (Some(frame), Some(window)) = (&exam.frame, &mut exam.window)
                                {
                                    theme::section_divider(ui, p);
                                    theme::section_title(ui, p, lang.text("灰阶显示", "Windowing"));
                                    let window_label =
                                        frame.windows.iter().find(|(_, w)| w == window).map_or(
                                            lang.text("自定义", "Custom"),
                                            |(name, _)| name.get(lang),
                                        );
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
                                    ui.add_enabled_ui(
                                        window.function != VoiFunction::Lookup,
                                        |ui| {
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
                                                    let min =
                                                        if window.function == VoiFunction::Linear {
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
                                        },
                                    );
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
                                        RichText::new(format!(
                                            "{} × {} px",
                                            frame.width, frame.height
                                        ))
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
                        }
                    });
            });
        if let Some(selection) = selected {
            self.request_frame(selection, 0, true);
        }
        if let Some(name) = image {
            self.show_associated(name);
        }
    }

    /// Empty canvas: what to do next, plus recent files. Returns the chosen open action.
    fn empty_state(&self, ui: &mut egui::Ui, rect: Rect, p: Palette) -> Option<OpenAction> {
        let lang = self.language;
        let painter = ui.painter_at(rect);
        let dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        if dragging {
            let zone = rect.shrink(16.0);
            painter.rect_filled(zone, theme::R_LG, p.selected_bg.gamma_multiply(0.6));
            for side in [
                [zone.left_top(), zone.right_top()],
                [zone.right_top(), zone.right_bottom()],
                [zone.right_bottom(), zone.left_bottom()],
                [zone.left_bottom(), zone.left_top()],
            ] {
                painter.extend(egui::Shape::dashed_line(
                    &side,
                    Stroke::new(1.5_f32, p.accent),
                    8.0,
                    6.0,
                ));
            }
        }
        let (title, detail) = if dragging {
            (
                lang.text("松开以打开", "Release to open"),
                lang.text(
                    "支持全片切片、DICOM 与常见图片",
                    "Whole slides, DICOM and images",
                ),
            )
        } else if self.loading {
            (
                lang.text("正在打开影像", "Opening image…"),
                lang.text("正在读取本地文件", "Reading local files…"),
            )
        } else if self.error.is_some() {
            (
                lang.text("无法打开影像", "Couldn’t open image"),
                lang.text("详情见窗口底部状态栏", "See the status bar for details."),
            )
        } else {
            (
                lang.text("拖放影像到此处", "Drop an image here"),
                lang.text(
                    "支持 JPEG、PNG、WebP、全片切片与 DICOM",
                    "JPEG, PNG, WebP, whole slides and DICOM",
                ),
            )
        };
        let show_actions = !dragging && !self.loading;
        let recent: Vec<&PathBuf> = if show_actions {
            self.recent.iter().take(5).collect()
        } else {
            Vec::new()
        };
        let width = 360.0_f32.min(rect.width() - 32.0);
        let recent_h = if recent.is_empty() {
            0.0
        } else {
            36.0 + recent.len() as f32 * 32.0 + 8.0
        };
        let height = 64.0 + 20.0 + 28.0 + 22.0 + if show_actions { 52.0 } else { 0.0 } + recent_h;
        let column = Rect::from_center_size(rect.center(), vec2(width, height));
        let mut action = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                ui.painter()
                    .circle_filled(r.center(), 32.0, p.surface_popup);
                if self.loading {
                    egui::Spinner::new()
                        .size(26.0)
                        .color(p.accent)
                        .paint_at(ui, Rect::from_center_size(r.center(), vec2(26.0, 26.0)));
                } else {
                    let o = r.center();
                    let st = Stroke::new(1.8_f32, p.accent_text);
                    ui.painter().rect_stroke(
                        Rect::from_center_size(o, vec2(30.0, 16.0)),
                        3.0,
                        st,
                        egui::StrokeKind::Middle,
                    );
                    ui.painter().circle_stroke(o + vec2(4.0, 0.0), 4.5, st);
                    ui.painter()
                        .line_segment([o + vec2(-8.0, -6.0), o + vec2(-8.0, 6.0)], st);
                }
                ui.add_space(20.0);
                ui.label(RichText::new(title).size(19.0).color(p.text_primary));
                ui.add_space(6.0);
                ui.label(RichText::new(detail).size(12.5).color(p.text_secondary));
                if show_actions {
                    ui.add_space(20.0);
                    let file = lang.text("打开文件", "Open File");
                    let folder = lang.text("打开文件夹", "Open Folder");
                    let measure = |t: &str| {
                        ui.painter()
                            .layout_no_wrap(
                                t.to_owned(),
                                FontId::proportional(13.0),
                                p.text_primary,
                            )
                            .size()
                            .x
                            + 44.0
                    };
                    let total = measure(file) + measure(folder) + 8.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(((ui.available_width() - total) * 0.5).max(0.0));
                        if theme::text_button(
                            ui,
                            p,
                            Some(Icon::File),
                            file,
                            theme::ButtonKind::Primary,
                            false,
                        )
                        .clicked()
                        {
                            action = Some(OpenAction::File);
                        }
                        if theme::text_button(
                            ui,
                            p,
                            Some(Icon::Folder),
                            folder,
                            theme::ButtonKind::Secondary,
                            false,
                        )
                        .on_hover_text(
                            lang.text("扫描 DICOM 检查目录", "Open a DICOM study folder"),
                        )
                        .clicked()
                        {
                            action = Some(OpenAction::Folder);
                        }
                    });
                }
                if !recent.is_empty() {
                    ui.add_space(24.0);
                    theme::surface(p)
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(width - 14.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(lang.text("最近打开", "Recent"))
                                        .size(11.5)
                                        .color(p.text_muted),
                                );
                            });
                            ui.add_space(2.0);
                            for path in recent {
                                let parent = path.parent().map(file_name).unwrap_or_default();
                                if theme::menu_item(
                                    ui,
                                    p,
                                    Some(Icon::Clock),
                                    &file_name(path),
                                    &parent,
                                )
                                .on_hover_text(path.display().to_string())
                                .clicked()
                                {
                                    action = Some(OpenAction::Recent(path.clone()));
                                }
                            }
                        });
                }
            });
        });
        action
    }

    fn canvas(&mut self, ctx: &Context) {
        let lang = self.language;
        let p = self.theme.palette();
        let mut step = 0;
        let mut open = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.canvas_bg))
            .show(ctx, |ui| {
                if self.desk_open
                    && let Some(desk) = &mut self.desk
                {
                    desk.canvas(ui, p, lang, self.wheel_zoom);
                    return;
                }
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
                    Content::Exam(exam) => exam.displayed_index.map(|index| {
                        let [w,h] = exam.selection.stack(&exam.catalog).frames[index].size;
                        let factor = exam
                            .displayed_index
                            .and_then(|i| exam.selection.stack(&exam.catalog).frames[i].spacing)
                            .map_or(1.0, |[row, col]| (row / col).clamp(0.01, 100.0));
                        [w.into(), f64::from(h) * factor]
                    }),
                    Content::Empty => None,
                };
                if matches!(&self.content, Content::Empty) {
                    self.hover = None;
                    open = self.empty_state(ui, rect, p);
                    return;
                }
                let ready = match &self.content {
                    Content::Raster(view) => !view.preview_only(),
                    Content::Slide(s) => s.associated_name.is_none() || s.associated.is_some(),
                    Content::Exam(e) => e.displayed_index.is_some(),
                    Content::Empty => false,
                };
                let mut actual_size = false;
                if let (Some(action), Some(size)) = (self.pending_zoom.take(), size) {
                    match action {
                        ZoomAction::Fit => self.camera.fit(rect, size),
                        ZoomAction::Actual => actual_size = ready,
                        ZoomAction::In => self.camera.zoom(1.25, rect.center(), rect, size),
                        ZoomAction::Out => self.camera.zoom(0.8, rect.center(), rect, size),
                    }
                }
                let (scroll, discrete, pinch, modifiers) = ctx.input(|i| {
                    let mut scroll = 0.0;
                    let mut discrete = false;
                    for event in &i.events {
                        if let egui::Event::MouseWheel { unit, delta, modifiers } = event {
                            let amount = if delta.y != 0.0 { delta.y } else if modifiers.shift { delta.x } else { 0.0 };
                            scroll += match unit { egui::MouseWheelUnit::Line => amount * 35.0, egui::MouseWheelUnit::Page => amount * 35.0, egui::MouseWheelUnit::Point => amount };
                            discrete |= *unit != egui::MouseWheelUnit::Point || amount.abs() >= 8.0;
                        }
                    }
                    (scroll, discrete, i.zoom_delta(), i.modifiers)
                });
                let multi = matches!(&self.content, Content::Exam(e) if e.selection.stack(&e.catalog).frames.len() > 1);
                let compact = rect.width() < 420.0;
                let grid = matches!(&self.content, Content::Slide(s) if s.associated_name.is_none());
                let bar_w = theme::zoom_bar_width(compact, grid);
                let bar = Rect::from_min_size(
                    pos2((rect.center().x - bar_w * 0.5).max(rect.left() + 4.0),
                         rect.bottom() - theme::EDGE - theme::CONTROL_H),
                    vec2(bar_w, theme::CONTROL_H));
                let controls = size.is_some() && rect.height() > 160.0;
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                let over_controls = pointer.is_some_and(|pos| controls && bar.expand(2.0).contains(pos));
                let on_canvas = response.hovered() && !over_controls;
                let zoom_scroll = zooms_on_scroll(multi, self.wheel_zoom, modifiers.shift);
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
                self.hover = response
                    .hover_pos()
                    .filter(|_| size.is_some())
                    .map(|pos| self.camera.unproject(rect, pos));
                let mut busy = self.show_loading_indicator();
                match &mut self.content {
                    Content::Raster(view) => {
                        if let Some(plan) = view.draw(&painter, &response, &self.camera, rect, lang) {
                            if matches!(plan, Plan::RasterDetail(_)) {
                                self.loading = true;
                                busy = true;
                            }
                            self.ticket = self.worker.plan(plan);
                        }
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
                            if self.grid.enabled
                                && let Some(size) = size
                            {
                                self.grid.draw(
                                    &painter,
                                    &self.camera,
                                    rect,
                                    size,
                                    slide.info.mpp,
                                    self.hover,
                                    lang,
                                );
                            }
                            let geometry_changed =
                                slide.navigator.update(self.camera.visible(rect));
                            if geometry_changed
                                || old_level != slide.canvas.displayed_level
                                || wanted.first().map(|t| t.level)
                                    != slide.requested.first().map(|t| t.level)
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
                            busy |= slide.requested.iter().any(|t| slide.canvas.missing(t));
                        }
                    }
                    Content::Exam(exam) => {
                        if multi && (on_canvas && !zoom_scroll) && pinch == 1.0 && scroll != 0.0 {
                            if discrete {
                                exam.scroll = 0.0;
                                step = -(scroll.signum() as i32);
                            } else {
                                step = wheel_steps(&mut exam.scroll, scroll);
                            }
                        }
                        if let (Some([w,h]), Some(color)) = (size, &exam.color) {
                            render::paint_texture(&painter, color, self.camera.project(rect,[0.,0.,w,h]));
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

                // Floating controls along the canvas edges.
                if busy {
                    theme::progress_line(&painter, p, rect);
                }
                let grid_calibrated = match &self.content {
                    Content::Slide(s) if s.associated_name.is_none() => Some(s.info.mpp.is_some()),
                    _ => None,
                };
                if size.is_some() && rect.height() > 160.0 {
                    let ratio = self.camera.pixel_scale() * f64::from(ctx.pixels_per_point());
                    if let Some(action) = theme::zoom_bar(
                        ui,
                        p,
                        bar,
                        ratio,
                        ready,
                        compact,
                        [
                            lang.text("适应", "Fit"),
                            lang.text("适应窗口    F", "Fit to window    F"),
                            lang.text("原始大小 · 按原图像素显示", "Actual size · native pixels"),
                            lang.text("缩小    −", "Zoom out    −"),
                            lang.text("放大    +", "Zoom in    +"),
                        ],
                    ) {
                        self.pending_zoom = Some(action);
                        ctx.request_repaint();
                    }
                    if let Some(calibrated) = grid_calibrated {
                        let (toggle, menu) = theme::zoom_bar_grid(
                            ui,
                            p,
                            bar,
                            compact,
                            self.grid.enabled,
                            self.grid.spacing_label(calibrated),
                            [
                                lang.text("参考网格    G", "Reference grid    G"),
                                lang.text("网格间距", "Grid spacing"),
                            ],
                        );
                        if toggle.clicked() {
                            self.grid.enabled = !self.grid.enabled;
                        }
                        if let Some(menu) = menu {
                            egui::Popup::menu(&menu)
                                .align(egui::RectAlign::TOP_START)
                                .show(|ui| self.grid.spacing_menu(ui, p, lang, calibrated));
                        }
                    }
                }
                if let Some(mpp) = draw_scale
                    && let Some((w, label)) =
                        theme::scale_bar_length(mpp / self.camera.pixel_scale(), 108.0)
                    && rect.right() - bar.right() > w.max(56.0) + 2.0 * theme::EDGE + 8.0
                {
                    theme::scale_bar(
                        &painter,
                        p,
                        pos2(rect.right() - theme::EDGE - 4.0, bar.bottom() - 12.0),
                        w,
                        label,
                    );
                }
                if let Content::Slide(slide) = &mut self.content
                    && slide.associated_name.is_none()
                    && rect.width() >= 520.0
                    && rect.height() >= 300.0
                    && let Some(size) = size
                {
                    let width = 204.0;
                    egui::Area::new(egui::Id::new("slide minimap"))
                        .fixed_pos(pos2(
                            rect.right() - theme::EDGE - width,
                            rect.top() + theme::EDGE,
                        ))
                        .order(egui::Order::Middle)
                        .show(ctx, |ui| {
                            theme::surface(p).show(ui, |ui| {
                                ui.set_width(width - 10.0);
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let expanded = !self.nav_collapsed;
                                let (head, toggle) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), theme::CONTROL_H - 10.0),
                                    Sense::click(),
                                );
                                if toggle.hovered() {
                                    ui.painter().rect_filled(head, theme::R_MD, p.hover_bg);
                                }
                                let color = if toggle.hovered() {
                                    p.text_primary
                                } else {
                                    p.text_secondary
                                };
                                theme::optical_text(
                                    ui.painter(),
                                    head,
                                    Some(head.left() + 10.0),
                                    lang.text("全片导航", "Navigator").to_owned(),
                                    FontId::proportional(13.0),
                                    color,
                                );
                                let c = head.right_center() - vec2(14.0, 0.0);
                                let dy = if expanded { -2.0 } else { 2.0 };
                                ui.painter().add(egui::Shape::line(
                                    vec![
                                        c + vec2(-3.5, -dy),
                                        c + vec2(0.0, dy),
                                        c + vec2(3.5, -dy),
                                    ],
                                    Stroke::new(1.4_f32, color),
                                ));
                                if toggle
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.nav_collapsed = expanded;
                                }
                                if expanded {
                                    slide.navigator.show(
                                        ui,
                                        &mut self.camera,
                                        size,
                                        slide.canvas.preview.as_ref(),
                                        lang,
                                        p,
                                    );
                                    ui.add_space(2.0);
                                }
                            });
                        });
                }
                if let Some((text, at)) = &self.toast
                    && !theme::toast(
                        ctx,
                        p,
                        bar.center_top() - vec2(0.0, 12.0),
                        (rect.width() - 120.0).clamp(180.0, 520.0),
                        text,
                        at.elapsed().as_secs_f32(),
                    )
                {
                    self.toast = None;
                }
            });
        if step != 0 {
            self.step(step);
        }
        if let Some(action) = open {
            self.open_action(action);
        }
    }
}

impl eframe::App for Viewer {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        let error = self
            .error
            .as_ref()
            .map(|e| self.language.diagnostic(e))
            .unwrap_or_default();
        if error != self.last_error {
            let reference_selected = matches!(&self.content, Content::Exam(exam)
                if exam.selection.stack(&exam.catalog).is_reference);
            self.toast =
                (!error.is_empty() && !reference_selected).then(|| (error.clone(), Instant::now()));
            self.last_error = error;
        }
        let path = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        if let Some(path) = path {
            self.set_source(Some(path));
        }
        if let Some(desk) = &mut self.desk {
            desk.poll();
        }
        if !ctx.wants_keyboard_input() && !egui::Popup::is_any_open(ctx) {
            use crate::workstation::Mode;
            let (open, folder, info, esc, m1, m2, m3, m4) = ctx.input(|i| {
                let plain = !i.modifiers.command && !i.modifiers.alt && !i.modifiers.ctrl;
                (
                    i.key_pressed(Key::O) && i.modifiers.command,
                    i.modifiers.shift,
                    i.key_pressed(Key::I) && plain,
                    i.key_pressed(Key::Escape),
                    i.key_pressed(Key::Num1) && plain,
                    i.key_pressed(Key::Num2) && plain,
                    i.key_pressed(Key::Num3) && plain,
                    i.key_pressed(Key::Num4) && plain,
                )
            });
            if open {
                self.open_dialog(folder);
            }
            if info && !matches!(self.content, Content::Empty) {
                self.info = !self.info;
            }
            if matches!(self.content, Content::Exam(_)) {
                if (esc && self.desk_open) || m1 {
                    self.set_exam_mode(ctx, None);
                } else if m2 {
                    self.set_exam_mode(ctx, Some(Mode::Mpr));
                } else if m3 {
                    self.set_exam_mode(ctx, Some(Mode::Compare));
                } else if m4 {
                    self.set_exam_mode(ctx, Some(Mode::ThreeD));
                }
            }
            if self.desk_open {
                if let Some(desk) = &mut self.desk {
                    desk.keys(ctx);
                }
            } else {
                let (fit, next, previous, zoom_in, zoom_out, grid) = ctx.input(|i| {
                    let plain = !i.modifiers.command && !i.modifiers.alt;
                    (
                        i.key_pressed(Key::F) && plain,
                        i.key_pressed(Key::PageDown) || i.key_pressed(Key::ArrowDown),
                        i.key_pressed(Key::PageUp) || i.key_pressed(Key::ArrowUp),
                        (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) && plain,
                        i.key_pressed(Key::Minus) && plain,
                        i.key_pressed(Key::G) && plain,
                    )
                });
                if grid
                    && let Content::Slide(slide) = &self.content
                    && slide.associated_name.is_none()
                {
                    self.grid.enabled = !self.grid.enabled;
                }
                if fit {
                    self.camera.auto_fit = true;
                }
                if zoom_in {
                    self.pending_zoom = Some(ZoomAction::In);
                }
                if zoom_out {
                    self.pending_zoom = Some(ZoomAction::Out);
                }
                if next {
                    self.step(1);
                }
                if previous {
                    self.step(-1);
                }
            }
        }
        self.toolbar(ctx);
        if self.desk_open
            && let Some(desk) = &mut self.desk
        {
            let p = self.theme.palette();
            egui::TopBottomPanel::top("workstation strip")
                .exact_height(36.0)
                .frame(theme::strip_frame(p))
                .show(ctx, |ui| desk.strip(ui, p, self.language));
        }
        self.status(ctx);
        self.sidebar(ctx);
        self.canvas(ctx);
    }
}

fn slice_position_text(lang: Language, shown: usize, total: usize, spatial: bool) -> String {
    let digits = total.ilog10() as usize + 1;
    match lang {
        Language::Chinese => format!(
            "第 {:>digits$} / {total} {}",
            shown + 1,
            if spatial { "层" } else { "帧" }
        ),
        Language::English => format!(
            "{} {:>digits$} / {total}",
            if spatial { "Slice" } else { "Frame" },
            shown + 1
        ),
    }
}

fn slider_wheel_steps(ui: &egui::Ui, scroll: &mut f32) -> i32 {
    let mut steps = 0;
    ui.input(|input| {
        for event in &input.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = event {
                if *unit != egui::MouseWheelUnit::Point || delta.y.abs() >= 8.0 {
                    *scroll = 0.0;
                    steps -= delta.y.signum() as i32;
                } else {
                    steps += wheel_steps(scroll, delta.y);
                }
            }
        }
    });
    steps
}

fn wheel_mode_combo(
    ui: &mut egui::Ui,
    p: Palette,
    lang: Language,
    font: &FontId,
    spatial: bool,
    wheel_zoom: &mut bool,
) -> bool {
    let slice_label = if spatial {
        lang.text("切层", "Slice")
    } else {
        lang.text("切帧", "Frame")
    };
    let current = if *wheel_zoom {
        lang.text("缩放", "Zoom")
    } else {
        slice_label
    };
    let old = *wheel_zoom;
    egui::ComboBox::from_id_salt("status wheel mode")
        .selected_text(
            RichText::new(format!("{}{}", lang.text("滚轮：", "Wheel: "), current))
                .font(font.clone())
                .color(p.text_secondary),
        )
        .width(105.0)
        .show_ui(ui, |ui| {
            if theme::selectable_row(ui, p, !*wheel_zoom, slice_label).clicked() {
                *wheel_zoom = false;
            }
            if theme::selectable_row(ui, p, *wheel_zoom, lang.text("缩放", "Zoom")).clicked() {
                *wheel_zoom = true;
            }
        })
        .response
        .on_hover_text(lang.text(
            "Shift 临时切换滚轮动作",
            "Hold Shift to switch the wheel action",
        ));
    old != *wheel_zoom
}

/// Thumbnail card for the slide's main image and associated images.
fn image_card(
    ui: &mut egui::Ui,
    p: Palette,
    width: f32,
    photo_h: f32,
    label: &str,
    texture: Option<(egui::TextureId, egui::Vec2)>,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, photo_h + 28.0), Sense::click());
    let painter = ui.painter();
    let hovered = response.hovered();
    if selected {
        painter.rect_filled(rect, theme::R_MD, p.selected_bg);
    } else if hovered {
        painter.rect_filled(rect, theme::R_MD, p.hover_bg);
    }
    let photo = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(width - 8.0, photo_h - 4.0));
    painter.rect_filled(photo, theme::R_SM, p.surface_control);
    match texture {
        Some((id, size)) => {
            let inner = photo.shrink(4.0);
            let scale = (inner.width() / size.x).min(inner.height() / size.y);
            theme::rounded_image(
                painter,
                id,
                Rect::from_center_size(inner.center(), size * scale),
                3,
            );
        }
        None => theme::paint_icon(painter, photo.center(), Icon::Image, p.text_muted),
    }
    if selected {
        painter.rect_stroke(
            photo,
            theme::R_SM,
            Stroke::new(1.5_f32, p.accent),
            egui::StrokeKind::Outside,
        );
    }
    let caption = Rect::from_min_max(pos2(rect.left(), photo.bottom()), rect.max);
    theme::optical_text(
        painter,
        caption,
        None,
        label.to_owned(),
        FontId::proportional(12.0),
        if selected {
            p.accent_text
        } else if hovered {
            p.text_primary
        } else {
            p.text_secondary
        },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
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

#[cfg(test)]
mod interaction_tests {
    use super::{wheel_steps, zooms_on_scroll};

    #[test]
    fn wheel_modes_and_shift_follow_active_stack() {
        for preference in [false, true] {
            for shift in [false, true] {
                assert!(zooms_on_scroll(false, preference, shift));
                assert_eq!(zooms_on_scroll(true, preference, shift), preference ^ shift);
            }
        }
    }

    #[test]
    fn continuous_scroll_retains_remainder_and_reverses_cleanly() {
        let mut remainder = 0.0;
        assert_eq!(wheel_steps(&mut remainder, -20.0), 0);
        assert_eq!(wheel_steps(&mut remainder, -20.0), 1);
        assert_eq!(remainder, -5.0);
        assert_eq!(wheel_steps(&mut remainder, 35.0), -1);
        assert_eq!(remainder, 0.0);
    }
}
