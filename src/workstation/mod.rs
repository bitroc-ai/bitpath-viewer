pub mod cine;
mod gpu;
mod roi;
mod view;
mod volume;

use crate::{
    dicom::Catalog,
    i18n::{Language, Text},
    source::Selection,
};
use anyhow::{Result, ensure};
use eframe::{
    egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2},
    egui_wgpu,
};
use gpu::{Gpu, Texture};
use roi::Region;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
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

#[derive(Clone, Copy, PartialEq)]
enum Mode {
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
    fn window_ui(&mut self, ui: &mut egui::Ui, l: Language) -> bool {
        let Some(loaded) = &self.loaded else {
            return false;
        };
        let before = self.window;
        let vol = &loaded.vol;
        ui.horizontal(|ui| {
            ui.label(l.text("窗位", "Level"));
            ui.add(egui::DragValue::new(&mut self.window[0]).speed(1.));
        });
        ui.horizontal(|ui| {
            ui.label(l.text("窗宽", "Width"));
            ui.add(
                egui::DragValue::new(&mut self.window[1])
                    .speed(1.)
                    .range(0.01..=f32::MAX),
            );
        });
        if ui
            .button(l.text("采集默认", "Acquisition default"))
            .clicked()
        {
            self.window = [vol.window.center, vol.window.width];
        }
        if vol.units.as_deref() == Some("HU") {
            ui.horizontal(|ui| {
                for (z, e, w) in [
                    ("软组织", "Soft tissue", [40., 400.]),
                    ("骨窗", "Bone", [400., 1600.]),
                    ("肺窗", "Lung", [-600., 1500.]),
                ] {
                    if ui.button(l.text(z, e)).clicked() {
                        self.window = w;
                    }
                }
            });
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
    auto_selected: bool,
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
            auto_selected: selected != sel,
            study,
        }
    }
    pub fn original(&self) -> Option<(Selection, usize)> {
        let p = &self.primary;
        let v = &p.loaded.as_ref()?.vol;
        let z = v.grid.voxel(p.point).0[2]
            .round()
            .clamp(0., (v.grid.dims[2] - 1) as f32);
        Some((p.sel, z as usize))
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
            self.auto_selected = false;
            self.clear_curve();
        } else {
            self.others[side - 1] = Some(Pane::load(ctx, &self.study, sel));
        }
    }
    fn pick_series(&self, ui: &mut egui::Ui, lang: Language, side: usize) -> Option<Selection> {
        let current = if side == 0 {
            Some(self.primary.sel)
        } else {
            self.others[side - 1].as_ref().map(|p| p.sel)
        };
        let study = self.primary.sel.study;
        let series = &self.study.studies[study].series;
        let label = |s: Selection| {
            format!(
                "{} · {} · {}",
                series[s.series]
                    .number
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".into()),
                series[s.series].label.get(lang),
                s.stack(&self.study).label.get(lang)
            )
        };
        let mut next = None;
        egui::ComboBox::from_id_salt(("desk-series", side))
            .width(205.)
            .selected_text(
                current
                    .map(&label)
                    .unwrap_or_else(|| lang.text("选择对照序列", "Choose comparison").into()),
            )
            .show_ui(ui, |ui| {
                for (i, se) in series.iter().enumerate() {
                    let mut order = (0..se.stacks.len()).collect::<Vec<_>>();
                    order.sort_by_key(|&i| se.stacks[i].phase);
                    for j in order {
                        let s = Selection {
                            study,
                            series: i,
                            stack: j,
                        };
                        if ui.selectable_label(current == Some(s), label(s)).clicked()
                            && current != Some(s)
                        {
                            next = Some(s);
                        }
                    }
                }
            });
        next
    }
    fn controls(&mut self, ui: &mut egui::Ui, l: Language) {
        ui.horizontal_wrapped(|ui| {
            let previous = self.mode;
            for (m, zh, en) in [
                (Mode::Mpr, "三平面", "MPR"),
                (Mode::Compare, "序列对照", "Compare"),
                (Mode::ThreeD, "三维", "3D"),
            ] {
                ui.selectable_value(&mut self.mode, m, l.text(zh, en));
            }
            if previous != self.mode && self.mode == Mode::Compare {
                if let Some(a) = &self.primary.loaded
                    && let Some(point) = a.vol.grid.snap(self.primary.point)
                {
                    self.primary.point = point;
                }
                self.sync(0);
            }
            ui.separator();
            if self.mode != Mode::Compare
                && let Some(s) = self.pick_series(ui, l, 0)
            {
                self.select(ui.ctx(), 0, s);
            }
            if self.auto_selected && self.mode != Mode::Compare {
                ui.weak(l.text(
                    "已自动选择可重建序列",
                    "Selected a reconstructable series automatically",
                ));
            }
            if self.mode == Mode::Compare {
                if self.others.len() < 3 && ui.button(l.text("添加视窗", "Add pane")).clicked()
                {
                    self.others.push(None);
                }
                if self.others.len() > 1
                    && ui.button(l.text("收起末窗", "Remove last pane")).clicked()
                {
                    self.others.pop();
                    self.sync(0);
                }
                ui.menu_button(l.text("联动", "Link"), |ui| {
                    for (i, (z, e)) in [
                        ("空间位置", "Patient position"),
                        ("缩放", "Zoom"),
                        ("平移", "Pan"),
                        ("窗宽窗位", "Window"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if ui.checkbox(&mut self.links[i], l.text(z, e)).changed() {
                            self.sync(0);
                        }
                    }
                });
            }
        });
        if self.mode != Mode::Compare
            && !self
                .primary
                .loaded
                .as_ref()
                .is_some_and(|v| v.vol.grid.spatial)
        {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.menu_button(l.text("显示窗", "Window"), |ui| {
                if self.mode == Mode::Compare {
                    ui.label(l.text("主序列", "Primary"));
                }
                if self.primary.window_ui(ui, l) && self.mode == Mode::Compare {
                    self.sync(0);
                }
                if self.mode == Mode::Compare {
                    for i in 0..self.others.len() {
                        if let Some(p) = &mut self.others[i] {
                            ui.separator();
                            ui.label(format!("{} {}", l.text("视窗", "Pane"), i + 2));
                            if ui.push_id(i, |ui| p.window_ui(ui, l)).inner {
                                self.sync(i + 1);
                            }
                        }
                    }
                }
            });
            if self.mode == Mode::ThreeD {
                ui.selectable_value(&mut self.surface, true, l.text("表面", "Surface"));
                ui.selectable_value(&mut self.surface, false, l.text("体渲染", "Volume"));
                if let Some(a) = &self.primary.loaded {
                    let [min, max] = a.vol.range;
                    ui.add(
                        egui::DragValue::new(&mut self.threshold)
                            .speed(((max - min) / 1000.).max(0.1))
                            .range(min..=max)
                            .prefix(l.text("阈值 ", "Level ")),
                    );
                }
                if !self.surface {
                    ui.add(
                        egui::Slider::new(&mut self.opacity, 0.005..=0.5)
                            .text(l.text("不透明度", "Opacity")),
                    );
                }
                ui.add(egui::Slider::new(&mut self.clip, 0.0..=0.99).text(l.text("裁切", "Clip")));
                ui.menu_button(l.text("视角", "View"), |ui| {
                    for (z, e, yaw) in [
                        ("正面", "Anterior", 0.),
                        ("侧面", "Lateral", std::f32::consts::FRAC_PI_2),
                        ("背面", "Posterior", std::f32::consts::PI),
                    ] {
                        if ui.button(l.text(z, e)).clicked() {
                            self.yaw = yaw;
                            self.pitch = 0.;
                            ui.close();
                        }
                    }
                });
                if ui.button(l.text("复位", "Reset")).clicked() {
                    self.yaw = -0.4;
                    self.pitch = 0.1;
                    self.zoom3 = 1.;
                    self.clip = 0.;
                }
            } else {
                for (t, z, e) in [
                    (Tool::Locate, "定位", "Locate"),
                    (Tool::Length, "距离", "Length"),
                    (Tool::Roi, "椭圆 ROI", "Ellipse ROI"),
                ] {
                    ui.selectable_value(&mut self.tool, t, l.text(z, e));
                }
                if self.mode == Mode::Mpr {
                    ui.separator();
                    egui::ComboBox::from_id_salt("projection")
                        .selected_text(["MPR", "MIP", "MinIP", "Avg"][self.slab as usize])
                        .show_ui(ui, |ui| {
                            for (i, name) in ["MPR", "MIP", "MinIP", "Avg"].iter().enumerate() {
                                ui.selectable_value(&mut self.slab, i as u8, *name);
                            }
                        });
                    if self.slab != 0 {
                        ui.add(
                            egui::DragValue::new(&mut self.thickness)
                                .range(0.1..=150.)
                                .suffix(" mm"),
                        );
                    }
                    ui.menu_button(l.text("斜切面", "Oblique"), |ui| {
                        ui.add(
                            egui::Slider::new(&mut self.angle, -180.0..=180.)
                                .text(l.text("旋转", "Rotation")),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.tilt, -90.0..=90.)
                                .text(l.text("倾斜", "Tilt")),
                        );
                        if ui.button(l.text("正交复位", "Reset axes")).clicked() {
                            self.angle = 0.;
                            self.tilt = 0.;
                        }
                    });
                }
                if (self.primary.mark.is_some()
                    || self.others.iter().flatten().any(|p| p.mark.is_some()))
                    && ui.button(l.text("清除测量", "Clear measurement")).clicked()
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
                        .add_enabled(
                            self.curve_job.is_none(),
                            egui::Button::new(l.text("时相曲线", "Phase curve")),
                        )
                        .clicked()
                {
                    self.start_curve(ui.ctx());
                }
            }
        });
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
    }
    pub fn show(&mut self, ctx: &egui::Context, l: Language) {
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
        egui::CentralPanel::default().show(ctx, |ui| self.panel(ui, l));
    }
    fn panel(&mut self, ui: &mut egui::Ui, l: Language) {
        self.controls(ui, l);
        if self.mode != Mode::Compare {
            let Some(v) = &self.primary.loaded else {
                ui.centered_and_justified(|ui| {
                    if let Some(e) = &self.primary.error {
                        ui.label(l.diagnostic(e));
                    } else {
                        ui.label(l.text("正在读取体数据…", "Loading volume…"));
                    }
                });
                return;
            };
            if let Some(reason) = &v.vol.reconstruction_error {
                let reason = l.diagnostic(reason);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.strong(l.text(
                        "无法重建 · 显示原始切面",
                        "Reconstruction unavailable · Native slices",
                    ));
                    ui.label(reason);
                    if let Some(sel) = Self::alternative_stack(&self.study, self.primary.sel) {
                        let series = &self.study.studies[sel.study].series[sel.series];
                        let name = series.label.get(l);
                        let total = sel.stack(&self.study).frames.len();
                        let label = match l {
                            Language::Chinese => format!("切换至 {name}（{total} 层）"),
                            Language::English => format!("Switch to {name} ({total} slices)"),
                        };
                        if ui.button(label).clicked() {
                            self.select(ui.ctx(), 0, sel);
                        }
                    }
                });
                let rect = ui.available_rect_before_wrap();
                if rect.width() >= 16. && rect.height() >= 16. {
                    self.view(ui, rect, 0, l);
                }
                return;
            }
        }
        match self.mode {
            Mode::ThreeD => {
                ui.small(l.text(
                    "拖动旋转 · 滚轮缩放 · 点击表面返回三视图",
                    "Drag to rotate · Wheel to zoom · Click a visible point for MPR",
                ));
            }
            _ => {
                ui.small(l.text("滚轮翻层 · Shift＋滚轮缩放 · 中键拖动平移 · 右键拖动调窗 · 拖出测量区域","Wheel: scroll · Shift-wheel: zoom · Middle drag: pan · Right drag: window · Drag to measure"));
            }
        }
        if self.mode == Mode::Compare && self.links[0] && self.incompatible {
            ui.label(l.text(
                "独立浏览：空间信息不足或切面方向不同",
                "Independent browsing: incompatible frame of reference or planes",
            ));
        }
        if self.curve_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.text("计算时相曲线…", "Computing phase curve…"));
            });
        }
        if let Some(curve) = &self.curve {
            match curve {
                Ok(c) => plot(ui, c, l),
                Err(e) => {
                    ui.label(l.diagnostic(e));
                }
            }
        }
        let area = ui.available_rect_before_wrap();
        if area.width() < 16. || area.height() < 16. {
            return;
        }
        let count = match self.mode {
            Mode::Mpr => 3,
            Mode::Compare => self.others.len() + 1,
            Mode::ThreeD => 1,
        };
        for i in 0..count {
            let compare = self.mode == Mode::Compare;
            let cells = if compare && count == 3 { 4 } else { count };
            let mut rect = panel_rect(area, cells, i);
            if compare {
                let header = Rect::from_min_size(rect.min, vec2(rect.width(), 25.));
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(header)
                        .id_salt(("pane selector", i)),
                    |ui| {
                        ui.horizontal(|ui| {
                            ui.small((i + 1).to_string());
                            if let Some(sel) = self.pick_series(ui, l, i) {
                                self.select(ui.ctx(), i, sel);
                            }
                        });
                    },
                );
                rect.min.y += 26.;
            }
            self.view(ui, rect, i, l);
        }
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
fn plot(ui: &mut egui::Ui, c: &Curve, l: Language) {
    ui.label(format!(
        "{} · {} · {}",
        l.text("ROI 平均信号", "ROI mean"),
        if c.seconds {
            l.text("采集时间 (s)", "Time (s)")
        } else {
            l.text("时相序号", "Phase index")
        },
        c.units
    ));
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.), Sense::hover());
    let r = rect.shrink2(vec2(20., 9.));
    let lo = c.samples.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
    let hi = c
        .samples
        .iter()
        .map(|p| p.1)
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
        Stroke::new(1.5_f32, Color32::LIGHT_BLUE),
    ));
    for (i, (p, (x, y))) in pts.into_iter().zip(&c.samples).enumerate() {
        ui.painter().circle_filled(p, 2.5, Color32::LIGHT_BLUE);
        ui.interact(
            Rect::from_center_size(p, Vec2::splat(14.)),
            ui.id().with(("curve", i)),
            Sense::hover(),
        )
        .on_hover_text(format!("{x:.1} / {y:.2} {}", c.units));
    }
}

#[cfg(test)]
mod tests;
