pub mod cine;
mod gpu;
mod roi;
mod view;
mod volume;

use crate::{
    dicom::Catalog,
    i18n::{Language, Text},
    source::Selection,
    theme::{self, ButtonKind, Icon, Palette},
};
use anyhow::{Result, ensure};
use eframe::{
    egui::{self, Color32, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2},
    egui_wgpu,
};
use gpu::{Gpu, Texture};
use roi::Region;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};
use volume::{Point, Volume, X, Y, Z};

struct Job<T> {
    rx: mpsc::Receiver<Result<T>>,
    cancel: Arc<AtomicBool>,
}
impl<T: Send + 'static> Job<T> {
    fn start(
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<T> + Send + 'static,
    ) -> Self {
        let (ctx, cancel) = (ctx.clone(), Arc::new(AtomicBool::new(false)));
        let stop = cancel.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work(&stop));
            ctx.request_repaint();
        });
        Self { rx, cancel }
    }
    fn take(&self) -> Option<Result<T>> {
        match self.rx.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(anyhow::anyhow!("Worker stopped"))),
        }
    }
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Mpr,
    Compare,
    ThreeD,
}
#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Locate,
    Length,
    Roi,
}
#[derive(Clone, Copy)]
enum Mark {
    Length(Point, Point),
    Roi(Region),
}
/// One-off notices shown as a toast instead of a permanent row of text.
#[derive(Clone, Copy)]
enum Notice {
    AutoSelected,
    Unlinked,
}
struct Loaded {
    vol: Arc<Volume>,
    tex: Texture,
}
struct Pane {
    sel: Selection,
    job: Option<Job<Volume>>,
    loaded: Option<Loaded>,
    error: Option<anyhow::Error>,
    point: Point,
    zoom: f32,
    pan: Point,
    scroll_remainder: [f32; 3],
    window: [f32; 2],
    mark: Option<Mark>,
    mark_value: Option<f64>,
    start: Option<Point>,
    outside: bool,
    unlinked: bool,
    resume: Option<(Point, Arc<str>)>,
}
impl Pane {
    fn load(ctx: &egui::Context, cat: &Arc<Catalog>, sel: Selection) -> Self {
        let catalog = cat.clone();
        Self {
            sel,
            job: Some(Job::start(ctx, move |stop| {
                Volume::load(sel.stack(&catalog), || stop.load(Ordering::Relaxed))
            })),
            loaded: None,
            error: None,
            point: Point::default(),
            zoom: 1.,
            pan: Point::default(),
            scroll_remainder: [0.; 3],
            window: [0., 1.],
            mark: None,
            mark_value: None,
            start: None,
            outside: false,
            unlinked: false,
            resume: None,
        }
    }
    /// Window presets and level/width fields, styled like the original sidebar.
    fn window_ui(&mut self, ui: &mut egui::Ui, p: Palette, l: Language, id: usize) -> bool {
        let Some(vol) = self.loaded.as_ref().map(|v| v.vol.clone()) else {
            return false;
        };
        let before = self.window;
        let mut presets = vec![(
            l.text("采集默认", "Acquisition default"),
            [vol.window.center, vol.window.width],
        )];
        if vol.units.as_deref() == Some("HU") {
            presets.extend([
                (l.text("软组织", "Soft tissue"), [40., 400.]),
                (l.text("骨窗", "Bone"), [400., 1600.]),
                (l.text("肺窗", "Lung"), [-600., 1500.]),
            ]);
        }
        let current = presets
            .iter()
            .find(|(_, w)| *w == self.window)
            .map_or(l.text("自定义", "Custom"), |(name, _)| *name);
        egui::ComboBox::from_id_salt(("desk window", id))
            .width(ui.available_width())
            .selected_text(current)
            .show_ui(ui, |ui| {
                for (name, w) in &presets {
                    if theme::selectable_row(ui, p, self.window == *w, name).clicked() {
                        self.window = *w;
                    }
                }
            });
        ui.add_space(4.0);
        let step = (self.window[1] * 0.005).clamp(0.05, 1000.0);
        theme::control_row(ui, p, l.text("窗位", "Window level"), |ui| {
            ui.add_sized(
                [108.0, 26.0],
                egui::DragValue::new(&mut self.window[0])
                    .speed(step)
                    .max_decimals(2),
            );
        });
        theme::control_row(ui, p, l.text("窗宽", "Window width"), |ui| {
            ui.add_sized(
                [108.0, 26.0],
                egui::DragValue::new(&mut self.window[1])
                    .speed(step)
                    .range(0.01..=f32::MAX)
                    .max_decimals(2),
            );
        });
        if let Some(units) = &vol.units {
            theme::kv_row(
                ui,
                p,
                l.text("单位", "Units"),
                RichText::new(units)
                    .font(FontId::proportional(12.5))
                    .color(p.text_primary),
            );
        }
        self.window != before
    }
    fn poll(&mut self, gpu: &Gpu) -> bool {
        let Some(result) = self.job.as_ref().and_then(Job::take) else {
            return false;
        };
        self.job = None;
        match result.and_then(|v| {
            Ok(Loaded {
                tex: gpu.upload(&v)?,
                vol: Arc::new(v),
            })
        }) {
            Ok(l) => {
                let g = &l.vol.grid;
                self.point = self
                    .resume
                    .take()
                    .and_then(|(p, id)| {
                        (g.reference.as_ref() == Some(&id) && g.contains(p)).then_some(p)
                    })
                    .unwrap_or_else(|| g.snap(g.center()).unwrap_or_else(|| g.center()));
                self.window = [l.vol.window.center, l.vol.window.width];
                self.loaded = Some(l);
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
}
struct Curve {
    samples: Vec<(f64, f64)>,
    seconds: bool,
    units: String,
}

/// View orientation state copied out of the desk so plane math can run while a pane is
/// mutably borrowed.
#[derive(Clone, Copy)]
struct Orient {
    mode: Mode,
    yaw: f32,
    pitch: f32,
    angle: f32,
    tilt: f32,
}
struct Axes {
    u: Point,
    v: Point,
    n: Point,
    native: bool,
    preview: bool,
    is3: bool,
}
fn axes(o: Orient, i: usize, grid: &volume::Grid) -> Axes {
    let compare = o.mode == Mode::Compare;
    let preview = !compare && !grid.spatial;
    let native = compare || preview;
    let is3 = o.mode == Mode::ThreeD && !preview;
    let (mut u, mut v) = if is3 {
        let u = X.rotate(Z, o.yaw);
        (u, (Z * (-1.)).rotate(Z, o.yaw).rotate(u, o.pitch))
    } else if native {
        (grid.steps[0].unit(), grid.steps[1].unit())
    } else {
        match i {
            0 => (X, Y),
            1 => (X, Z * (-1.)),
            _ => (Y, Z * (-1.)),
        }
    };
    if !is3 && !native {
        let rot = |p: Point| {
            p.rotate(X, o.tilt.to_radians())
                .rotate(Z, o.angle.to_radians())
        };
        u = rot(u);
        v = rot(v);
    }
    Axes {
        u,
        v,
        n: u.cross(v).unit(),
        native,
        preview,
        is3,
    }
}

pub struct Desk {
    gpu: Gpu,
    primary: Pane,
    others: Vec<Option<Pane>>,
    mode: Mode,
    tool: Tool,
    links: [bool; 4],
    incompatible: bool,
    slab: u8,
    thickness: f32,
    angle: f32,
    tilt: f32,
    surface: bool,
    threshold: f32,
    opacity: f32,
    clip: f32,
    yaw: f32,
    pitch: f32,
    zoom3: f32,
    curve_job: Option<Job<Curve>>,
    curve: Option<Result<Curve>>,
    initial_slice: Option<usize>,
    /// View (MPR plane or comparison pane) the status bar, keyboard and Cine act on.
    active: usize,
    entry: Selection,
    notice: Option<(Notice, Instant)>,
    study: Arc<Catalog>,
}
impl Desk {
    pub fn new(
        state: egui_wgpu::RenderState,
        ctx: &egui::Context,
        study: Arc<Catalog>,
        sel: Selection,
        index: usize,
    ) -> Self {
        let selected = if volume::Grid::from_stack(sel.stack(&study), 1, 1).is_ok() {
            sel
        } else {
            Self::alternative_stack(&study, sel).unwrap_or(sel)
        };
        Self {
            gpu: Gpu::new(state),
            primary: Pane::load(ctx, &study, selected),
            others: vec![None],
            mode: Mode::Mpr,
            tool: Tool::Locate,
            links: [true, true, true, false],
            incompatible: false,
            slab: 0,
            thickness: 8.,
            angle: 0.,
            tilt: 0.,
            surface: true,
            threshold: 0.,
            opacity: 0.08,
            clip: 0.,
            yaw: -0.4,
            pitch: 0.1,
            zoom3: 1.,
            curve_job: None,
            curve: None,
            initial_slice: (selected == sel).then_some(index),
            active: 0,
            entry: sel,
            notice: (selected != sel).then(|| (Notice::AutoSelected, Instant::now())),
            study,
        }
    }
    pub fn can_compare(study: &Catalog, sel: Selection) -> bool {
        !sel.stack(study).is_reference
            && study.studies[sel.study]
                .series
                .iter()
                .flat_map(|series| &series.stacks)
                .filter(|stack| !stack.is_reference)
                .flat_map(|stack| &stack.frames)
                .nth(1)
                .is_some()
    }
    /// Whether MPR and 3D can open on this study, directly or on another series.
    pub fn can_reconstruct(study: &Catalog, sel: Selection) -> bool {
        !sel.stack(study).is_reference
            && (volume::Grid::from_stack(sel.stack(study), 1, 1).is_ok()
                || Self::alternative_stack(study, sel).is_some())
    }
    pub fn same_study(&self, study: &Arc<Catalog>) -> bool {
        Arc::ptr_eq(&self.study, study)
    }
    pub fn mode(&self) -> Mode {
        self.mode
    }
    pub fn set_mode(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.active = 0;
        if mode == Mode::Compare {
            if let Some(a) = &self.primary.loaded
                && let Some(point) = a.vol.grid.snap(self.primary.point)
            {
                self.primary.point = point;
            }
            self.sync(0);
        }
    }
    /// Reuse cached volumes when re-entering from the original image viewer, reloading the
    /// primary pane only if the user switched to a different series in the meantime.
    pub fn retarget(&mut self, ctx: &egui::Context, sel: Selection, index: usize, mode: Mode) {
        let selected = if mode == Mode::Compare
            || volume::Grid::from_stack(sel.stack(&self.study), 1, 1).is_ok()
        {
            sel
        } else {
            Self::alternative_stack(&self.study, sel).unwrap_or(sel)
        };
        if self.primary.sel != selected {
            self.select(ctx, 0, selected);
            self.initial_slice = (selected == sel).then_some(index);
            if selected != sel {
                self.notice = Some((Notice::AutoSelected, Instant::now()));
            }
        } else if selected == sel {
            self.focus_slice(sel, index);
        } else if self.entry != sel {
            self.notice = Some((Notice::AutoSelected, Instant::now()));
        }
        self.entry = sel;
        self.set_mode(mode);
    }
    /// Move the primary series to a native slice chosen in the original viewer.
    pub fn focus_slice(&mut self, sel: Selection, index: usize) {
        if self.primary.sel != sel {
            return;
        }
        match &self.primary.loaded {
            Some(v) if v.vol.grid.spatial => {
                let g = &v.vol.grid;
                let mut q = g.voxel(self.primary.point);
                q.0[2] = index.min(g.dims[2] - 1) as f32;
                self.primary.point = g.world(q);
                if self.mode == Mode::Compare {
                    self.sync(0);
                }
            }
            Some(_) => {}
            None => self.initial_slice = Some(index),
        }
    }
    pub fn original(&mut self) -> Option<(Selection, usize)> {
        let p = &self.primary;
        let v = &p.loaded.as_ref()?.vol;
        let z = v.grid.voxel(p.point).0[2]
            .round()
            .clamp(0., (v.grid.dims[2] - 1) as f32);
        self.entry = p.sel;
        Some((p.sel, z as usize))
    }
    pub fn busy(&self) -> bool {
        self.primary.job.is_some()
            || self.others.iter().flatten().any(|p| p.job.is_some())
            || self.curve_job.is_some()
    }
    pub fn is_spatial(&self) -> bool {
        self.mode == Mode::Mpr
            || self
                .pane(self.side(self.active))
                .and_then(|p| p.loaded.as_ref())
                .is_some_and(|l| l.vol.grid.spatial)
    }
    /// Sample readout at the active crosshair for the status bar (e.g. `64.5 HU`).
    pub fn sample_text(&self, l: Language) -> Option<String> {
        if self.mode == Mode::ThreeD {
            return None;
        }
        let pane = self.pane(self.side(self.active))?;
        let vol = &pane.loaded.as_ref()?.vol;
        if (!vol.grid.spatial && self.mode != Mode::Compare) || pane.outside {
            return None;
        }
        vol.sample(pane.point).map(|x| {
            format!(
                "{x:.1} {}",
                vol.units.as_deref().unwrap_or(l.text("信号", "signal"))
            )
        })
    }
    pub fn hint(&self, l: Language, wheel_zoom: bool) -> &'static str {
        if self.mode == Mode::ThreeD {
            l.text(
                "拖动旋转 · 滚轮缩放 · 单击表面定位到三平面",
                "Drag: rotate · Wheel: zoom · Click surface: locate in MPR",
            )
        } else if wheel_zoom {
            l.text(
                "滚轮缩放 · Shift＋滚轮翻层 · 中键平移 · 右键调窗",
                "Wheel: zoom · Shift-wheel: scroll · Middle drag: pan · Right drag: window",
            )
        } else {
            l.text(
                "滚轮翻层 · Shift＋滚轮缩放 · 中键平移 · 右键调窗",
                "Wheel: scroll · Shift-wheel: zoom · Middle drag: pan · Right drag: window",
            )
        }
    }
    fn orient(&self) -> Orient {
        Orient {
            mode: self.mode,
            yaw: self.yaw,
            pitch: self.pitch,
            angle: self.angle,
            tilt: self.tilt,
        }
    }
    /// Pane shown in view `i`: comparison panes map one to one, other modes show the primary.
    fn side(&self, i: usize) -> usize {
        if self.mode == Mode::Compare { i } else { 0 }
    }
    fn pane(&self, side: usize) -> Option<&Pane> {
        if side == 0 {
            Some(&self.primary)
        } else {
            self.others.get(side - 1)?.as_ref()
        }
    }
    fn pane_mut(&mut self, side: usize) -> Option<&mut Pane> {
        if side == 0 {
            Some(&mut self.primary)
        } else {
            self.others.get_mut(side - 1)?.as_mut()
        }
    }
    pub fn active_zoom(&self) -> Option<f32> {
        if self.mode == Mode::ThreeD {
            self.primary.loaded.as_ref().map(|_| self.zoom3)
        } else {
            self.pane(self.side(self.active))
                .filter(|p| p.loaded.is_some())
                .map(|p| p.zoom)
        }
    }
    pub fn zoom_step(&mut self, factor: f32) {
        if self.mode == Mode::ThreeD {
            self.zoom3 = (self.zoom3 * factor).clamp(0.25, 8.0);
            return;
        }
        let side = self.side(self.active);
        if let Some(pane) = self.pane_mut(side) {
            pane.zoom = (pane.zoom * factor).clamp(0.2, 16.0);
        }
        if self.mode == Mode::Compare {
            self.sync(side);
        }
    }
    /// Slice index and count along the active view's normal, for the status bar and Cine.
    pub fn position(&self) -> Option<(usize, usize)> {
        let i = self.active;
        let pane = self.pane(self.side(i))?;
        let g = &pane.loaded.as_ref()?.vol.grid;
        let a = axes(self.orient(), i, g);
        if a.is3 {
            return None;
        }
        if a.native {
            let z = g.voxel(pane.point).0[2].round();
            return Some((z.clamp(0., (g.dims[2] - 1) as f32) as usize, g.dims[2]));
        }
        let step = g.pitch(a.n);
        let total = ((g.span(a.n) / step).round() as usize).max(1);
        let at = (pane.point - g.center()).dot(a.n) / step + (total - 1) as f32 * 0.5;
        Some((at.round().clamp(0., (total - 1) as f32) as usize, total))
    }
    pub fn seek(&mut self, target: usize) -> bool {
        let Some((index, _)) = self.position() else {
            return false;
        };
        if index == target {
            return false;
        }
        let (o, i) = (self.orient(), self.active);
        let side = self.side(i);
        let Some(pane) = self.pane_mut(side) else {
            return false;
        };
        let next = {
            let Some(l) = &pane.loaded else {
                return false;
            };
            let g = &l.vol.grid;
            let a = axes(o, i, g);
            let next = if a.native {
                let mut q = g.voxel(pane.point);
                q.0[2] = target as f32;
                g.world(q)
            } else {
                pane.point + a.n * ((target as f32 - index as f32) * g.pitch(a.n))
            };
            if !g.contains(next) {
                return false;
            }
            next
        };
        pane.point = next;
        pane.outside = false;
        if self.mode == Mode::Compare {
            self.sync(side);
        }
        true
    }
    /// Step the active view by `delta` slices; `wrap` loops at either end.
    pub fn step(&mut self, delta: i32, wrap: bool) -> bool {
        let Some((index, total)) = self.position() else {
            return false;
        };
        let mut next = index as i64 + i64::from(delta);
        if !(0..total as i64).contains(&next) {
            if !wrap {
                return false;
            }
            next = next.rem_euclid(total as i64);
        }
        self.seek(next as usize)
    }
    /// Desk shortcuts: V / D / E pick a tool, arrows/Page step slices, F/+/- adjust zoom.
    pub fn keys(&mut self, ctx: &egui::Context) {
        let (locate, length, roi, next, previous, fit, zoom_in, zoom_out) = ctx.input(|i| {
            let plain = !i.modifiers.command && !i.modifiers.alt;
            (
                i.key_pressed(egui::Key::V) && plain,
                i.key_pressed(egui::Key::D) && plain,
                i.key_pressed(egui::Key::E) && plain,
                i.key_pressed(egui::Key::PageDown) || i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::PageUp) || i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::F) && plain,
                (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)) && plain,
                i.key_pressed(egui::Key::Minus) && plain,
            )
        });
        if self.mode != Mode::ThreeD {
            for (pressed, tool) in [
                (locate, Tool::Locate),
                (length, Tool::Length),
                (roi, Tool::Roi),
            ] {
                if pressed {
                    self.tool = tool;
                }
            }
        }
        if fit {
            self.reset_view();
        }
        if zoom_in {
            self.zoom_step(1.25);
        }
        if zoom_out {
            self.zoom_step(0.8);
        }
        if next {
            self.step(1, false);
        }
        if previous {
            self.step(-1, false);
        }
    }
    fn clear_curve(&mut self) {
        self.curve_job = None;
        self.curve = None;
    }
    fn select(&mut self, ctx: &egui::Context, side: usize, sel: Selection) {
        if side == 0 {
            let resume = self
                .primary
                .loaded
                .as_ref()
                .and_then(|v| Some((self.primary.point, v.vol.grid.reference.clone()?)));
            self.primary = Pane::load(ctx, &self.study, sel);
            self.primary.resume = resume;
            self.initial_slice = None;
            self.clear_curve();
        } else {
            self.others[side - 1] = Some(Pane::load(ctx, &self.study, sel));
        }
    }
    fn series_label(&self, s: Selection, l: Language) -> String {
        let series = &self.study.studies[s.study].series[s.series];
        let number = series
            .number
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into());
        if series.stacks.len() > 1 {
            format!(
                "{number} · {} · {}",
                series.label.get(l),
                s.stack(&self.study).label.get(l)
            )
        } else {
            format!("{number} · {}", series.label.get(l))
        }
    }
    /// Series list in the same row style as the original sidebar; multi-stack series
    /// expand their stacks under the selected row.
    fn series_list(
        &self,
        ui: &mut egui::Ui,
        p: Palette,
        l: Language,
        side: usize,
    ) -> Option<Selection> {
        let current = self.pane(side).map(|p| p.sel);
        let study = self.primary.sel.study;
        let mut next = None;
        ui.spacing_mut().item_spacing.y = 3.0;
        for (i, se) in self.study.studies[study].series.iter().enumerate() {
            let mut order = (0..se.stacks.len())
                .filter(|&j| !se.stacks[j].is_reference)
                .collect::<Vec<_>>();
            if order.is_empty() {
                continue;
            }
            order.sort_by_key(|&j| se.stacks[j].phase);
            let first = Selection {
                study,
                series: i,
                stack: order[0],
            };
            let same = current.is_some_and(|c| c.series == i);
            let label = format!(
                "{} · {}",
                se.number
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".into()),
                se.label.get(l)
            );
            let frames: usize = order.iter().map(|&j| se.stacks[j].frames.len()).sum();
            let tip = match l {
                Language::Chinese => format!("{} · {frames} 幅图像", se.modality),
                Language::English => format!("{} · {frames} images", se.modality),
            };
            if theme::selectable_row(ui, p, same, &label)
                .on_hover_text(tip)
                .clicked()
                && !same
            {
                next = Some(first);
            }
            if same && se.stacks.len() > 1 {
                ui.indent(("desk stacks", side, i), |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    for &j in &order {
                        let s = Selection { stack: j, ..first };
                        let text = format!(
                            "{} ({})",
                            se.stacks[j].label.get(l),
                            se.stacks[j].frames.len()
                        );
                        if theme::selectable_row(ui, p, current == Some(s), &text).clicked()
                            && current != Some(s)
                        {
                            next = Some(s);
                        }
                    }
                });
            }
        }
        next
    }
    pub fn reset_view(&mut self) {
        if self.mode == Mode::ThreeD {
            self.yaw = -0.4;
            self.pitch = 0.1;
            self.zoom3 = 1.;
            self.clip = 0.;
            return;
        }
        for p in std::iter::once(Some(&mut self.primary))
            .chain(self.others.iter_mut().map(Option::as_mut))
            .flatten()
        {
            p.zoom = 1.;
            p.pan = Point::default();
        }
        if self.mode == Mode::Mpr {
            self.angle = 0.;
            self.tilt = 0.;
        }
        if self.mode == Mode::Compare {
            self.sync(0);
        }
    }
    fn has_marks(&self) -> bool {
        self.primary.mark.is_some() || self.others.iter().flatten().any(|p| p.mark.is_some())
    }
    fn links_ui(&mut self, ui: &mut egui::Ui, p: Palette, l: Language) {
        for (i, (z, e)) in [
            ("空间位置", "Patient position"),
            ("缩放", "Zoom"),
            ("平移", "Pan"),
            ("窗宽窗位", "Window"),
        ]
        .iter()
        .enumerate()
        {
            if theme::toggle_switch(ui, p, &mut self.links[i], l.text(z, e)).changed() {
                self.sync(0);
            }
        }
    }
    fn projection_menu(&mut self, ui: &mut egui::Ui, p: Palette, l: Language) {
        ui.set_width(260.);
        for (i, (name, z, e)) in [
            ("MPR", "单层重建", "Single slice"),
            ("MIP", "最大密度投影", "Maximum intensity"),
            ("MinIP", "最小密度投影", "Minimum intensity"),
            ("Avg", "平均密度投影", "Average intensity"),
        ]
        .into_iter()
        .enumerate()
        {
            let text = format!("{name}   {}", l.text(z, e));
            if theme::selectable_row(ui, p, self.slab == i as u8, &text).clicked() {
                self.slab = i as u8;
            }
        }
        if self.slab != 0 {
            theme::section_divider(ui, p);
            theme::slider_row(
                ui,
                p,
                l.text("层厚", "Slab"),
                &mut self.thickness,
                1.0..=100.0,
                1.0,
                |v| format!("{v:.0} mm"),
            );
        }
    }
    fn view_presets_menu(&mut self, ui: &mut egui::Ui, p: Palette, l: Language) {
        ui.set_min_width(150.);
        for (z, e, yaw, pitch) in [
            ("正面", "Anterior", 0., 0.),
            ("左侧", "Left", std::f32::consts::FRAC_PI_2, 0.),
            ("背面", "Posterior", std::f32::consts::PI, 0.),
            ("右侧", "Right", -std::f32::consts::FRAC_PI_2, 0.),
            ("顶面", "Superior", 0., 1.55),
        ] {
            if theme::menu_item(ui, p, None, l.text(z, e), "").clicked() {
                self.yaw = yaw;
                self.pitch = pitch;
                ui.close();
            }
        }
    }

    /// Secondary toolbar: tools on the left, mode options in the middle, actions on the right.
    pub fn strip(&mut self, ui: &mut egui::Ui, p: Palette, l: Language) {
        let total_w = ui.available_width();
        let compact = total_w < 540.0;
        let show_zoom = total_w >= 680.0;
        let divider = |ui: &mut egui::Ui| {
            ui.add_space(6.);
            theme::toolbar_divider(ui, p);
            ui.add_space(6.);
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let spatial = self.mode == Mode::Compare
                || self
                    .primary
                    .loaded
                    .as_ref()
                    .is_some_and(|v| v.vol.grid.spatial);
            if self.mode == Mode::ThreeD {
                let items = [
                    (l.text("表面", "Surface"), None),
                    (l.text("体渲染", "Volume"), None),
                ];
                if let Some(i) = theme::segmented(ui, p, &items, usize::from(!self.surface)) {
                    self.surface = i == 0;
                }
                divider(ui);
                let view = theme::text_button(
                    ui,
                    p,
                    None,
                    l.text("视角", "View"),
                    ButtonKind::Ghost,
                    true,
                );
                egui::Popup::menu(&view).show(|ui| self.view_presets_menu(ui, p, l));
            } else {
                ui.add_enabled_ui(spatial, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (t, icon, z, e, key) in [
                        (Tool::Locate, Icon::Crosshair, "定位", "Locate", "V"),
                        (Tool::Length, Icon::Ruler, "距离", "Length", "D"),
                        (Tool::Roi, Icon::Ellipse, "椭圆 ROI", "Ellipse ROI", "E"),
                    ] {
                        let tip = format!("{}    {key}", l.text(z, e));
                        if theme::icon_button(ui, p, icon, &tip, self.tool == t).clicked() {
                            self.tool = t;
                        }
                    }
                });
                divider(ui);
                if compact {
                    let more = theme::text_button(
                        ui,
                        p,
                        Some(Icon::More),
                        l.text("更多", "More"),
                        ButtonKind::Ghost,
                        true,
                    );
                    egui::Popup::menu(&more)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            if self.mode == Mode::Mpr {
                                self.projection_menu(ui, p, l);
                            } else {
                                ui.set_width(220.);
                                theme::section_title(ui, p, l.text("视窗布局", "Layout"));
                                let items = [
                                    (l.text("双窗", "2"), None),
                                    (l.text("三窗", "3"), None),
                                    (l.text("四窗", "4"), None),
                                ];
                                if let Some(k) =
                                    theme::segmented(ui, p, &items, self.others.len() - 1)
                                {
                                    self.others.resize_with(k + 1, || None);
                                    self.active = self.active.min(k + 1);
                                    self.sync(0);
                                }
                                theme::section_divider(ui, p);
                                theme::section_title(ui, p, l.text("联动", "Linking"));
                                self.links_ui(ui, p, l);
                            }
                        });
                } else if self.mode == Mode::Mpr {
                    ui.add_enabled_ui(spatial, |ui| {
                        let names = ["MPR", "MIP", "MinIP", "Avg"];
                        let label = if self.slab == 0 {
                            names[0].to_owned()
                        } else {
                            format!("{} {:.0} mm", names[self.slab as usize], self.thickness)
                        };
                        let button =
                            theme::text_button(ui, p, None, &label, ButtonKind::Ghost, true)
                                .on_hover_text(l.text("投影方式与层厚", "Projection and slab"));
                        egui::Popup::menu(&button)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| self.projection_menu(ui, p, l));
                        if self.angle != 0. || self.tilt != 0. {
                            let tag = format!("{:.0}° / {:.0}°", self.angle, self.tilt);
                            if theme::chip(ui, p, &tag, true)
                                .on_hover_text(
                                    l.text("点击复位斜切面", "Click to reset oblique axes"),
                                )
                                .clicked()
                            {
                                self.angle = 0.;
                                self.tilt = 0.;
                            }
                        }
                    });
                } else {
                    let items = [
                        (l.text("双窗", "2 panes"), None),
                        (l.text("三窗", "3 panes"), None),
                        (l.text("四窗", "4 panes"), None),
                    ];
                    if let Some(k) = theme::segmented(ui, p, &items, self.others.len() - 1) {
                        self.others.resize_with(k + 1, || None);
                        self.active = self.active.min(k + 1);
                        self.sync(0);
                    }
                    ui.add_space(4.);
                    let linked_any = self.links.iter().any(|&v| v);
                    let link = theme::icon_button(
                        ui,
                        p,
                        Icon::Link,
                        l.text("视窗联动设置", "Pane linking"),
                        linked_any,
                    );
                    egui::Popup::menu(&link)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            ui.set_width(200.);
                            theme::section_title(ui, p, l.text("视窗联动", "Linking"));
                            self.links_ui(ui, p, l);
                        });
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if theme::text_button(
                    ui,
                    p,
                    None,
                    l.text("复位视图", "Reset view"),
                    ButtonKind::Ghost,
                    false,
                )
                .on_hover_text(l.text("复位缩放、平移与角度    F", "Reset zoom, pan and axes    F"))
                .clicked()
                {
                    self.reset_view();
                }
                if show_zoom && let Some(z) = self.active_zoom() {
                    divider(ui);
                    if theme::text_button(ui, p, None, "+", ButtonKind::Ghost, false)
                        .on_hover_text(l.text("放大    +", "Zoom in    +"))
                        .clicked()
                    {
                        self.zoom_step(1.25);
                    }
                    let (zr, _) = ui.allocate_exact_size(vec2(46.0, 28.0), Sense::hover());
                    theme::optical_text(
                        ui.painter(),
                        zr,
                        None,
                        theme::zoom_label(f64::from(z)),
                        FontId::monospace(12.0),
                        p.text_secondary,
                    );
                    if theme::text_button(ui, p, None, "−", ButtonKind::Ghost, false)
                        .on_hover_text(l.text("缩小    −", "Zoom out    −"))
                        .clicked()
                    {
                        self.zoom_step(0.8);
                    }
                }
                if self.mode != Mode::ThreeD && self.has_marks() {
                    divider(ui);
                    if theme::text_button(
                        ui,
                        p,
                        None,
                        l.text("清除测量", "Clear measurement"),
                        ButtonKind::Ghost,
                        false,
                    )
                    .clicked()
                    {
                        self.primary.mark = None;
                        for p in self.others.iter_mut().flatten() {
                            p.mark = None;
                        }
                        self.clear_curve();
                    }
                    if matches!(self.primary.mark, Some(Mark::Roi(_)))
                        && cine::phases(&self.study, self.primary.sel).len() > 1
                        && ui
                            .add_enabled_ui(self.curve_job.is_none(), |ui| {
                                theme::text_button(
                                    ui,
                                    p,
                                    None,
                                    l.text("时相曲线", "Phase curve"),
                                    ButtonKind::Ghost,
                                    false,
                                )
                            })
                            .inner
                            .clicked()
                    {
                        self.start_curve(ui.ctx());
                    }
                }
            });
        });
    }

    /// Side panel sections for the active view, in the original sidebar's style.
    pub fn sidebar(&mut self, ui: &mut egui::Ui, p: Palette, l: Language) {
        let compare = self.mode == Mode::Compare;
        let side = self.side(self.active);
        let title = if compare {
            match l {
                Language::Chinese => format!("视窗 {} 序列", side + 1),
                Language::English => format!("Pane {} series", side + 1),
            }
        } else {
            l.text("DICOM 序列", "DICOM Series").to_owned()
        };
        theme::section_title(ui, p, &title);
        if let Some(s) = self.series_list(ui, p, l, side) {
            self.select(ui.ctx(), side, s);
        }
        if let Some(pane) = self.pane_mut(side)
            && pane.loaded.is_some()
        {
            theme::section_divider(ui, p);
            theme::section_title(ui, p, l.text("灰阶显示", "Windowing"));
            if pane.window_ui(ui, p, l, side) && compare {
                self.sync(side);
            }
        }
        let spatial = self
            .primary
            .loaded
            .as_ref()
            .is_some_and(|v| v.vol.grid.spatial);
        match self.mode {
            Mode::Mpr if spatial => {
                theme::section_divider(ui, p);
                theme::section_title(ui, p, l.text("斜切面", "Oblique planes"));
                theme::slider_row(
                    ui,
                    p,
                    l.text("旋转", "Rotation"),
                    &mut self.angle,
                    -180.0..=180.0,
                    1.0,
                    |v| format!("{v:.0}°"),
                );
                theme::slider_row(
                    ui,
                    p,
                    l.text("倾斜", "Tilt"),
                    &mut self.tilt,
                    -90.0..=90.0,
                    1.0,
                    |v| format!("{v:.0}°"),
                );
                ui.add_space(2.);
                ui.add_enabled_ui(self.angle != 0. || self.tilt != 0., |ui| {
                    if theme::text_button(
                        ui,
                        p,
                        None,
                        l.text("正交复位", "Reset axes"),
                        ButtonKind::Secondary,
                        false,
                    )
                    .clicked()
                    {
                        self.angle = 0.;
                        self.tilt = 0.;
                    }
                });
            }
            Mode::ThreeD if spatial => {
                theme::section_divider(ui, p);
                theme::section_title(ui, p, l.text("三维渲染", "3D rendering"));
                if let Some(vol) = self.primary.loaded.as_ref().map(|v| v.vol.clone()) {
                    let [min, max] = vol.range;
                    let hu = vol.units.as_deref() == Some("HU");
                    let units = vol.units.clone().unwrap_or_default();
                    let step = if hu {
                        1.0
                    } else {
                        ((max - min) / 500.).max(0.001)
                    };
                    theme::slider_row(
                        ui,
                        p,
                        l.text("阈值", "Threshold"),
                        &mut self.threshold,
                        min..=max,
                        step,
                        |v| format!("{v:.0} {units}").trim_end().to_owned(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(6., 6.);
                        let auto = vol.surface_level();
                        let mut presets = vec![(l.text("自动", "Auto"), auto)];
                        if hu {
                            presets.extend([
                                (l.text("骨骼", "Bone"), 300.),
                                (l.text("软组织", "Soft tissue"), 40.),
                                (l.text("皮肤", "Skin"), -400.),
                            ]);
                        }
                        for (name, value) in presets {
                            let value = value.clamp(min, max);
                            if theme::chip(ui, p, name, (self.threshold - value).abs() < 0.5)
                                .clicked()
                            {
                                self.threshold = value;
                            }
                        }
                    });
                    ui.add_space(2.);
                }
                if !self.surface {
                    theme::slider_row(
                        ui,
                        p,
                        l.text("不透明度", "Opacity"),
                        &mut self.opacity,
                        0.005..=0.5,
                        0.005,
                        |v| format!("{:.1} %", v * 100.),
                    );
                }
                theme::slider_row(
                    ui,
                    p,
                    l.text("裁切", "Clip"),
                    &mut self.clip,
                    0.0..=0.99,
                    0.01,
                    |v| format!("{:.0} %", v * 100.),
                );
            }
            Mode::Compare => {
                theme::section_divider(ui, p);
                theme::section_title(ui, p, l.text("联动", "Linking"));
                self.links_ui(ui, p, l);
            }
            _ => {}
        }
        if self.curve_job.is_some() || self.curve.is_some() {
            theme::section_divider(ui, p);
            theme::section_title(ui, p, l.text("时相曲线", "Phase curve"));
            if self.curve_job.is_some() {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                    ui.label(
                        RichText::new(l.text("正在计算…", "Computing…"))
                            .font(FontId::proportional(12.5))
                            .color(p.text_secondary),
                    );
                });
            }
            match &self.curve {
                Some(Ok(c)) => plot(ui, p, c, l),
                Some(Err(e)) => {
                    ui.label(
                        RichText::new(l.diagnostic(e))
                            .font(FontId::proportional(12.5))
                            .color(p.error_text),
                    );
                }
                None => {}
            }
        }
    }
    fn start_curve(&mut self, ctx: &egui::Context) {
        let Some(Mark::Roi(roi)) = self.primary.mark else {
            return;
        };
        let Some(active) = self.primary.loaded.as_ref().map(|l| l.vol.clone()) else {
            return;
        };
        let sel = self.primary.sel;
        let cat = self.study.clone();
        self.curve = None;
        self.curve_job = Some(Job::start(ctx, move |stop| {
            let mut samples = Vec::new();
            let mut times = Vec::new();
            for (phase, stack) in cine::phases(&cat, sel) {
                ensure!(!stop.load(Ordering::Relaxed), "Cancelled");
                let s = Selection { stack, ..sel }.stack(&cat);
                let v = if stack == sel.stack {
                    active.clone()
                } else {
                    Arc::new(Volume::load(s, || stop.load(Ordering::Relaxed))?)
                };
                ensure!(
                    v.grid.shares(&active.grid) && v.units == active.units,
                    Text::pair(
                        "时相坐标系或信号单位不匹配",
                        "Phase reference or signal units differ"
                    )
                );
                for x in [-1., 1.] {
                    for y in [-1., 1.] {
                        ensure!(
                            v.grid.contains(
                                roi.center
                                    + roi.u * (roi.radii[0] * x)
                                    + roi.v * (roi.radii[1] * y)
                            ),
                            Text::pair("ROI 超出某个时相范围", "ROI outside a phase")
                        );
                    }
                }
                let mean = roi.mean(&v).ok_or_else(|| anyhow::anyhow!("Empty ROI"))?;
                samples.push((f64::from(phase), mean));
                times.push(
                    s.frames
                        .iter()
                        .filter_map(|f| f.acquisition_time)
                        .min_by(f64::total_cmp),
                );
            }
            let seconds =
                times.iter().all(Option::is_some) && times.windows(2).all(|w| w[1] > w[0]);
            if seconds {
                let t0 = times[0].unwrap();
                for ((x, _), t) in samples.iter_mut().zip(times) {
                    *x = t.unwrap() - t0;
                }
            }
            Ok(Curve {
                samples,
                seconds,
                units: active.units.clone().unwrap_or_default(),
            })
        }));
    }
    fn sync(&mut self, from: usize) {
        let source = if from == 0 {
            Some(&self.primary)
        } else {
            self.others[from - 1].as_ref()
        };
        let Some(source) = source else { return };
        let Some(volume) = source.loaded.as_ref().map(|v| v.vol.clone()) else {
            return;
        };
        let (sel, point, zoom, pan, window) = (
            source.sel,
            source.point,
            source.zoom,
            source.pan,
            source.window,
        );
        let ga = &volume.grid;
        let was_incompatible = self.incompatible;
        self.incompatible = false;
        let panes = std::iter::once(Some(&mut self.primary))
            .chain(self.others.iter_mut().map(Option::as_mut));
        for (index, pane) in panes.enumerate() {
            let Some(b) = pane else { continue };
            b.outside = false;
            b.unlinked = false;
            if index == from {
                continue;
            }
            let Some(lb) = &b.loaded else { continue };
            let gb = &lb.vol.grid;
            if self.links[0] {
                match cine::match_point(
                    sel.stack(&self.study),
                    ga.voxel(point),
                    b.sel.stack(&self.study),
                ) {
                    cine::Match::Point(q) => b.point = gb.world(q),
                    cine::Match::Outside => b.outside = true,
                    cine::Match::Unavailable => {
                        b.unlinked = true;
                        self.incompatible = true;
                    }
                }
            }
            if self.links[1] {
                b.zoom = zoom;
            }
            if self.links[2] && ga.shares(gb) {
                b.pan = pan + ga.center() - gb.center();
            }
            if self.links[3] && volume.units == lb.vol.units {
                b.window = window;
            }
        }
        if self.incompatible && !was_incompatible && self.mode == Mode::Compare {
            self.notice = Some((Notice::Unlinked, Instant::now()));
        }
    }
    /// Receive finished volume and curve jobs.
    pub fn poll(&mut self) {
        let first = self.primary.poll(&self.gpu);
        if first {
            let a = &self.primary.loaded.as_ref().unwrap().vol;
            let g = &a.grid;
            if let Some(i) = self.initial_slice.take() {
                let mut q = g.voxel(g.center());
                q.0[2] = i.min(g.dims[2] - 1) as f32;
                self.primary.point = g.world(q);
            }
            self.threshold = a.surface_level();
        }
        let mut second = false;
        for p in self.others.iter_mut().flatten() {
            second |= p.poll(&self.gpu);
        }
        if first || second {
            self.sync(0);
        }
        if let Some(result) = self.curve_job.as_ref().and_then(Job::take) {
            self.curve_job = None;
            self.curve = Some(result);
        }
    }
    /// Standalone layout used by the GPU tests: strip on top, views below.
    #[cfg(test)]
    pub fn show(&mut self, ctx: &egui::Context, l: Language) {
        let p = theme::ThemeMode::Night.palette();
        self.poll();
        egui::TopBottomPanel::top("desk strip")
            .exact_height(36.)
            .frame(theme::strip_frame(p))
            .show(ctx, |ui| self.strip(ui, p, l));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.canvas_bg))
            .show(ctx, |ui| self.canvas(ui, p, l, false));
    }
    /// Viewports, the reconstruction banner, comparison pane badges and notices.
    pub fn canvas(&mut self, ui: &mut egui::Ui, p: Palette, l: Language, wheel_zoom: bool) {
        let area = ui.available_rect_before_wrap().shrink(4.);
        if area.width() < 16. || area.height() < 16. {
            return;
        }
        let compare = self.mode == Mode::Compare;
        let mut banner = None;
        if !compare {
            let Some(v) = &self.primary.loaded else {
                let text = match &self.primary.error {
                    Some(e) => l.diagnostic(e),
                    None => l.text("正在读取体数据…", "Loading volume…").into(),
                };
                let color = if self.primary.error.is_some() {
                    p.error_text
                } else {
                    p.text_secondary
                };
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new(text).size(13.).color(color));
                    });
                });
                return;
            };
            if let Some(reason) = &v.vol.reconstruction_error {
                banner = Some(l.diagnostic(reason));
            }
        }
        let count = match self.mode {
            _ if banner.is_some() => 1,
            Mode::Mpr => 3,
            Mode::Compare => self.others.len() + 1,
            Mode::ThreeD => 1,
        };
        let cells = if compare && count == 3 { 4 } else { count };
        let mut close = None;
        for i in 0..count {
            let rect = panel_rect(area, cells, i);
            self.view(ui, p, rect, i, l, wheel_zoom);
            if count > 1 && i == self.active {
                ui.painter().rect_stroke(
                    rect,
                    4.,
                    Stroke::new(1.0_f32, p.accent.gamma_multiply(0.75)),
                    egui::StrokeKind::Inside,
                );
            }
            if compare && self.pane_badge(ui, p, l, rect, i) {
                close = Some(i);
            }
        }
        if let Some(i) = close {
            self.others.remove(i - 1);
            self.active = 0;
            self.sync(0);
        }
        if let Some(reason) = banner {
            self.banner(ui, p, l, area, &reason);
        }
        if let Some((notice, at)) = self.notice {
            let text = match notice {
                Notice::AutoSelected => l.text(
                    "当前序列无法三维重建，已切换到可重建的序列",
                    "This series cannot be reconstructed; switched to one that can",
                ),
                Notice::Unlinked => l.text(
                    "部分视窗缺少空间信息或切面方向不同，已改为独立浏览",
                    "Some panes lack a shared frame of reference or plane; browsing them independently",
                ),
            };
            if !theme::toast_tinted(
                ui.ctx(),
                p,
                area.center_bottom() - vec2(0., 16.),
                (area.width() - 120.).clamp(180., 520.),
                text,
                at.elapsed().as_secs_f32(),
                p.accent,
            ) {
                self.notice = None;
            }
        }
    }
    /// Floating card explaining why only native slices are shown, with a one-click fix.
    fn banner(&mut self, ui: &mut egui::Ui, p: Palette, l: Language, area: Rect, reason: &str) {
        let width = (area.width() - 48.).clamp(200., 600.);
        let rect = Rect::from_min_size(
            pos2(area.center().x - width * 0.5, area.top() + 12.),
            vec2(width, 120.),
        );
        let alternative = Self::alternative_stack(&self.study, self.primary.sel);
        let mut switch = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            theme::surface(p)
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.;
                            ui.label(
                                RichText::new(l.text(
                                    "无法三维重建，正在显示原始切面",
                                    "Reconstruction unavailable; showing native slices",
                                ))
                                .size(13.)
                                .strong()
                                .color(p.text_primary),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(reason).size(12.).color(p.text_secondary),
                                )
                                .truncate(),
                            )
                            .on_hover_text(reason);
                        });
                        if let Some(sel) = alternative {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let series = &self.study.studies[sel.study].series[sel.series];
                                    let name = series.label.get(l);
                                    let total = sel.stack(&self.study).frames.len();
                                    let label = match l {
                                        Language::Chinese => format!("切换至 {name}（{total} 层）"),
                                        Language::English => {
                                            format!("Switch to {name} ({total} slices)")
                                        }
                                    };
                                    if theme::text_button(
                                        ui,
                                        p,
                                        None,
                                        &label,
                                        ButtonKind::Primary,
                                        false,
                                    )
                                    .clicked()
                                    {
                                        switch = Some(sel);
                                    }
                                },
                            );
                        }
                    });
                });
        });
        if let Some(sel) = switch {
            self.select(ui.ctx(), 0, sel);
        }
    }
    /// Series badge in a comparison pane's corner (click to change series) and a close
    /// button for extra panes. Returns true when the pane should close.
    fn pane_badge(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        l: Language,
        rect: Rect,
        i: usize,
    ) -> bool {
        let current = self.pane(i).map(|pane| pane.sel);
        let text = current.map_or_else(
            || l.text("选择对照序列", "Choose series").to_owned(),
            |s| self.series_label(s, l),
        );
        let font = FontId::proportional(12.5);
        let max = (rect.width() - 74.).max(60.);
        let shown = theme::middle_ellipsis(ui.painter(), &text, &font, max);
        let width = ui
            .painter()
            .layout_no_wrap(shown.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let badge = Rect::from_min_size(rect.min + vec2(8., 8.), vec2(width + 30., 26.));
        let response = ui
            .interact(badge, ui.id().with(("pane badge", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(&text);
        let ink = p.overlay_accent;
        ui.painter().rect_filled(
            badge,
            theme::R_SM,
            Color32::from_black_alpha(if response.hovered() { 215 } else { 165 }),
        );
        theme::optical_text(
            ui.painter(),
            badge,
            Some(badge.left() + 10.),
            shown,
            font,
            ink,
        );
        theme::paint_icon(
            ui.painter(),
            pos2(badge.right() - 12., badge.center().y),
            Icon::Chevron(true),
            ink,
        );
        let mut next = None;
        egui::Popup::menu(&response).show(|ui| {
            ui.set_min_width(260.);
            egui::ScrollArea::vertical()
                .max_height(360.)
                .show(ui, |ui| next = self.series_list(ui, p, l, i));
            if next.is_some() {
                ui.close();
            }
        });
        if response.clicked() {
            self.active = i;
        }
        if let Some(s) = next {
            self.select(ui.ctx(), i, s);
            self.active = i;
        }
        if i == 0 || self.others.len() < 2 {
            return false;
        }
        let r = Rect::from_min_size(pos2(rect.right() - 32., rect.top() + 8.), vec2(24., 24.));
        let close = ui
            .interact(r, ui.id().with(("pane close", i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(l.text("关闭此视窗", "Close pane"));
        ui.painter().rect_filled(
            r,
            theme::R_SM,
            Color32::from_black_alpha(if close.hovered() { 215 } else { 150 }),
        );
        theme::paint_icon(ui.painter(), r.center(), Icon::Close, p.overlay_text);
        close.clicked()
    }
    fn alternative_stack(study: &Catalog, current: Selection) -> Option<Selection> {
        study.studies[current.study]
            .series
            .iter()
            .enumerate()
            .flat_map(|(series, entry)| {
                (0..entry.stacks.len()).map(move |stack| Selection {
                    series,
                    stack,
                    ..current
                })
            })
            .filter(|&sel| {
                sel != current && volume::Grid::from_stack(sel.stack(study), 1, 1).is_ok()
            })
            .max_by_key(|&sel| {
                (
                    sel.stack(study).frames.len(),
                    std::cmp::Reverse((sel.series, sel.stack)),
                )
            })
    }
}

fn panel_rect(area: Rect, count: usize, index: usize) -> Rect {
    let gap = 4.;
    if count == 4 {
        let size = (area.size() - Vec2::splat(gap)) * 0.5;
        return Rect::from_min_size(
            area.min
                + vec2(
                    (index % 2) as f32 * (size.x + gap),
                    (index / 2) as f32 * (size.y + gap),
                ),
            size,
        );
    }
    if count == 3 && area.width() >= 650. && area.width() < area.height() * 2.65 {
        let left = (area.width() - gap) * 0.54;
        if index == 0 {
            return Rect::from_min_size(area.min, vec2(left, area.height()));
        }
        let h = (area.height() - gap) * 0.5;
        return Rect::from_min_size(
            area.min + vec2(left + gap, (index - 1) as f32 * (h + gap)),
            vec2(area.width() - left - gap, h),
        );
    }
    let vertical = area.width() < 650. && area.height() > area.width();
    let groups = if vertical {
        vec2(1., count as f32)
    } else {
        vec2(count as f32, 1.)
    };
    let size = (area.size() + Vec2::splat(gap)) / groups - Vec2::splat(gap);
    let offset = if vertical {
        vec2(0., (size.y + gap) * index as f32)
    } else {
        vec2((size.x + gap) * index as f32, 0.)
    };
    Rect::from_min_size(area.min + offset, size)
}

fn plot(ui: &mut egui::Ui, p: Palette, c: &Curve, l: Language) {
    let axis = if c.seconds {
        l.text("采集时间 (s)", "Time (s)")
    } else {
        l.text("时相序号", "Phase index")
    };
    let header = if c.units.is_empty() {
        format!("{} · {axis}", l.text("ROI 平均信号", "ROI mean"))
    } else {
        format!(
            "{} ({}) · {axis}",
            l.text("ROI 平均信号", "ROI mean"),
            c.units
        )
    };
    ui.label(
        RichText::new(header)
            .font(FontId::proportional(12.0))
            .color(p.text_secondary),
    );
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 96.), Sense::hover());
    ui.painter()
        .rect_filled(rect, theme::R_SM, p.surface_control);
    let r = rect.shrink2(vec2(14., 12.));
    let lo = c
        .samples
        .iter()
        .map(|pt| pt.1)
        .fold(f64::INFINITY, f64::min);
    let hi = c
        .samples
        .iter()
        .map(|pt| pt.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let left = c.samples[0].0;
    let right = c.samples.last().unwrap().0;
    let pts: Vec<_> = c
        .samples
        .iter()
        .map(|&(x, y)| {
            pos2(
                r.left() + ((x - left) / (right - left).max(0.001)) as f32 * r.width(),
                r.bottom() - ((y - lo) / (hi - lo).max(0.001)) as f32 * r.height(),
            )
        })
        .collect();
    ui.painter().add(egui::Shape::line(
        pts.clone(),
        Stroke::new(1.6_f32, p.accent),
    ));
    for (i, (pt, (x, y))) in pts.into_iter().zip(&c.samples).enumerate() {
        ui.painter().circle_filled(pt, 3.0, p.accent_text);
        ui.interact(
            Rect::from_center_size(pt, Vec2::splat(14.)),
            ui.id().with(("curve", i)),
            Sense::hover(),
        )
        .on_hover_text(format!("{x:.1} / {y:.2} {}", c.units).trim_end().to_owned());
    }
}

#[cfg(test)]
mod tests;
