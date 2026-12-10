use super::*;

struct ViewPlane {
    u: Point,
    v: Point,
    n: Point,
    center: Point,
    scale: f32,
    rect: Rect,
}
impl ViewPlane {
    fn at(&self, p: Pos2) -> Point {
        let d = (p - self.rect.center()) / self.scale;
        self.center + self.u * d.x + self.v * d.y
    }
    fn pixel(&self, p: Point) -> Pos2 {
        let d = p - self.center;
        self.rect.center() + vec2(d.dot(self.u), d.dot(self.v)) * self.scale
    }
}

impl Desk {
    pub(super) fn view(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        rect: Rect,
        i: usize,
        l: Language,
        wheel_zoom: bool,
    ) {
        let compare = self.mode == Mode::Compare;
        let orient = self.orient();
        let side = if compare { i } else { 0 };
        let reference_span = if compare && self.links[1] {
            self.primary.loaded.as_ref().map(|a| {
                [
                    a.vol.grid.span(a.vol.grid.steps[0].unit()),
                    a.vol.grid.span(a.vol.grid.steps[1].unit()),
                ]
            })
        } else {
            None
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4., Color32::BLACK);
        let pane = if side == 0 {
            &mut self.primary
        } else {
            let Some(other) = self.others[side - 1].as_mut() else {
                if ui
                    .interact(rect, ui.id().with(("workstation", i)), Sense::click())
                    .clicked()
                {
                    self.active = i;
                }
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    l.text(
                        "点击左上角或右侧栏选择对照序列",
                        "Choose a series from the corner badge or sidebar",
                    ),
                    FontId::proportional(13.),
                    Color32::from_gray(150),
                );
                return;
            };
            other
        };
        let Some(loaded) = &pane.loaded else {
            if ui
                .interact(rect, ui.id().with(("workstation", i)), Sense::click())
                .clicked()
            {
                self.active = i;
            }
            let msg = pane
                .error
                .as_ref()
                .map(|e| l.diagnostic(e))
                .unwrap_or_else(|| l.text("正在读取体数据…", "Loading volume…").into());
            let galley = painter.layout(
                msg,
                egui::FontId::proportional(13.),
                Color32::LIGHT_GRAY,
                (rect.width() - 20.).max(20.),
            );
            painter.galley(
                rect.center() - galley.size() * 0.5,
                galley,
                Color32::LIGHT_GRAY,
            );
            return;
        };
        let vol = &loaded.vol;
        let grid = &vol.grid;
        let Axes {
            u,
            v,
            n,
            native,
            preview,
            is3,
        } = axes(orient, i, grid);
        let shape = reference_span.unwrap_or_else(|| [grid.span(u), grid.span(v)]);
        let zoom = if is3 { self.zoom3 } else { pane.zoom };
        let sc = (rect.width() / shape[0]).min(rect.height() / shape[1]) * zoom * 0.94;
        let base = grid.center();
        let center = if is3 {
            base
        } else {
            base + n * (pane.point - base).dot(n) + u * pane.pan.dot(u) + v * pane.pan.dot(v)
        };
        // All orthographic rays meet this patient-space clipping plane at the same depth.
        let clip_depth = (self.clip - 0.5) * grid.span(n);
        let plane = ViewPlane {
            u,
            v,
            n,
            center,
            scale: sc,
            rect,
        };
        let step = if native {
            grid.steps[2].dot(n).abs()
        } else {
            grid.pitch(n)
        };
        let response = ui.interact(
            rect,
            ui.id().with(("workstation", i)),
            Sense::click_and_drag(),
        );
        let mut changed = false;
        let mut changed_mark = false;
        let mut jump = false;
        let mut zoomed = false;
        if response.hovered() {
            let (dy, shift) = ui.input(|i| (i.raw_scroll_delta.y, i.modifiers.shift));
            if is3 || (wheel_zoom ^ shift) {
                if dy != 0. {
                    if is3 {
                        self.zoom3 = (self.zoom3 * (dy * 0.008).exp()).clamp(0.25, 8.);
                    } else {
                        pane.zoom = (pane.zoom * (dy * 0.008).exp()).clamp(0.2, 16.);
                        changed = true;
                    }
                    zoomed = true;
                    ui.ctx().request_repaint();
                }
            } else {
                let remainder = &mut pane.scroll_remainder[if native { 0 } else { i }];
                ui.input(|input| {
                    for event in &input.events {
                        let egui::Event::MouseWheel { unit, delta, .. } = event else {
                            continue;
                        };
                        let lines = match unit {
                            egui::MouseWheelUnit::Point => delta.y / 35.,
                            egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => delta.y,
                        };
                        if *remainder * lines < 0. {
                            *remainder = 0.;
                        }
                        *remainder += lines;
                        let steps = remainder.trunc() as i32;
                        *remainder -= steps as f32;
                        for _ in 0..steps.unsigned_abs() {
                            let next = pane.point + n * (step * steps.signum() as f32);
                            if !grid.contains(next) {
                                break;
                            }
                            pane.point = if native {
                                grid.snap(next).unwrap_or(next)
                            } else {
                                next
                            };
                            changed = true;
                        }
                    }
                });
                if changed {
                    ui.ctx().request_repaint();
                }
            }
        }
        let delta = ui.input(|i| i.pointer.delta());
        if is3 && response.dragged_by(egui::PointerButton::Primary) {
            self.yaw += delta.x * 0.01;
            self.pitch = (self.pitch + delta.y * 0.01).clamp(-1.55, 1.55);
        }
        if !is3 && response.dragged_by(egui::PointerButton::Middle) {
            pane.pan = pane.pan - u * (delta.x / sc) - v * (delta.y / sc);
            changed = true;
        }
        if !is3 && response.dragged_by(egui::PointerButton::Secondary) {
            let speed = pane.window[1].max(1.) * 0.008;
            pane.window[0] += delta.y * speed;
            pane.window[1] = (pane.window[1] + delta.x * speed).max(0.01);
            changed = true;
        }
        let pointer = response.interact_pointer_pos().map(|p| plane.at(p));
        let mut hit = None;
        if is3
            && response.clicked()
            && let Some(p) = pointer
        {
            hit = pick(
                vol,
                p,
                n,
                RayStyle {
                    threshold: self.threshold,
                    clip: clip_depth,
                    surface: self.surface,
                    width: pane.window[1],
                    density: self.opacity,
                },
            );
            jump = hit.is_some();
        }
        if !is3 && !preview {
            if self.tool == Tool::Locate
                && (response.clicked() || response.dragged_by(egui::PointerButton::Primary))
            {
                hit = pointer.filter(|p| grid.contains(*p));
            }
            if self.tool != Tool::Locate && grid.calibrated {
                if response.drag_started_by(egui::PointerButton::Primary) {
                    pane.start = ui
                        .input(|i| i.pointer.press_origin())
                        .map(|p| plane.at(p))
                        .filter(|p| grid.contains(*p));
                }
                if (response.dragged_by(egui::PointerButton::Primary)
                    || response.drag_stopped_by(egui::PointerButton::Primary))
                    && let (Some(a), Some(b)) = (pane.start, pointer)
                    && grid.contains(b)
                {
                    pane.mark = Some(if self.tool == Tool::Length {
                        Mark::Length(a, b)
                    } else {
                        let d = b - a;
                        Mark::Roi(Region {
                            center: (a + b) * 0.5,
                            u,
                            v,
                            radii: [d.dot(u).abs() * 0.5, d.dot(v).abs() * 0.5],
                        })
                    });
                    pane.mark_value = None;
                    changed_mark = true;
                }
                if response.drag_stopped_by(egui::PointerButton::Primary) {
                    pane.start = None;
                    if let Some(Mark::Roi(r)) = pane.mark {
                        pane.mark_value = r.mean(vol);
                    }
                }
            }
        }
        if let Some(p) = hit {
            pane.point = p;
            pane.outside = false;
            changed = true;
        }
        let mode = if is3 {
            if self.surface { 4 } else { 5 }
        } else if native {
            0
        } else {
            self.slab
        };
        let direction = grid.vector(n);
        let pitch = if is3 {
            step * 0.75
        } else {
            step.min(self.thickness.max(0.1)) * 0.65
        };
        self.gpu.draw(
            &painter,
            rect,
            &loaded.tex,
            [
                grid.voxel(center).uniform(0.),
                grid.vector(u * (rect.width() / sc))
                    .uniform(grid.vector(u).norm()),
                grid.vector(v * (rect.height() / sc))
                    .uniform(grid.vector(v).norm()),
                direction.uniform(pitch.max(0.001)),
                [pane.window[0], pane.window[1], self.threshold, 0.],
                [mode as f32, self.thickness, clip_depth, self.opacity],
                [
                    u8::from(vol.invert) as f32,
                    0.,
                    0.,
                    if vol.window.function == crate::dicom::VoiFunction::Lookup {
                        1.
                    } else {
                        vol.window.function as u32 as f32
                    },
                ],
            ],
        );
        let font = egui::FontId::proportional(13.);
        let ink = p.overlay_accent;
        if !compare {
            let label = if is3 {
                l.text("三维", "3D").to_owned()
            } else if native {
                self.study.studies[pane.sel.study].series[pane.sel.series]
                    .label
                    .get(l)
                    .to_owned()
            } else {
                [
                    l.text("轴位", "Axial"),
                    l.text("冠状位", "Coronal"),
                    l.text("矢状位", "Sagittal"),
                ][i]
                    .to_owned()
            };
            painter.text(
                rect.min + vec2(10., 8.),
                egui::Align2::LEFT_TOP,
                label,
                font.clone(),
                ink,
            );
        }
        if !is3 {
            let tag = |p: Point| {
                let (c, idx) =
                    p.0.into_iter()
                        .enumerate()
                        .map(|(i, v)| (v, i))
                        .max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
                        .unwrap();
                if c > 0. {
                    ["L", "P", "S"][idx]
                } else {
                    ["R", "A", "I"][idx]
                }
            };
            if grid.spatial {
                caption(&painter, rect.center_top() + vec2(0., 12.), tag(v * (-1.)));
                caption(&painter, rect.left_center() + vec2(9., 0.), tag(u * (-1.)));
            }
            let c = plane.pixel(pane.point);
            let thin = Stroke::new(1.0_f32, ink.gamma_multiply(0.7));
            if !pane.outside && !preview {
                for (a, b) in [
                    (pos2(rect.left(), c.y), c - vec2(4., 0.)),
                    (c + vec2(4., 0.), pos2(rect.right(), c.y)),
                    (pos2(c.x, rect.top()), c - vec2(0., 4.)),
                    (c + vec2(0., 4.), pos2(c.x, rect.bottom())),
                ] {
                    painter.line_segment([a, b], thin);
                }
            }
            let mut info = if preview {
                String::new()
            } else if !grid.calibrated && self.tool != Tool::Locate {
                l.text("缺少测量标定", "Missing measurement calibration")
                    .to_owned()
            } else if pane.outside {
                l.text("超出对侧扫描范围", "Outside comparison coverage")
                    .to_owned()
            } else {
                vol.sample(pane.point)
                    .map(|x| {
                        format!(
                            "{x:.1} {}",
                            vol.units.as_deref().unwrap_or(l.text("信号", "signal"))
                        )
                    })
                    .unwrap_or_default()
            };
            if native {
                let slice = grid.voxel(pane.point).0[2].round() as usize + 1;
                info = format!("{slice}/{}   {info}", grid.dims[2]);
                if compare && pane.unlinked {
                    info.push_str(l.text(" · 独立浏览", " · Unlinked"));
                }
            }
            if !preview && let Some(mark) = pane.mark {
                let on_plane = |p: Point| (p - center).dot(plane.n).abs() < step * 0.5;
                let line = Stroke::new(1.5_f32, Color32::YELLOW);
                match mark {
                    Mark::Length(a, b) if on_plane(a) && on_plane(b) => {
                        painter.line_segment([plane.pixel(a), plane.pixel(b)], line);
                        info.push_str(&format!("   {:.1} mm", (a - b).norm()));
                    }
                    Mark::Roi(r) if on_plane(r.center) && r.u.cross(r.v).dot(n).abs() > 0.999 => {
                        let points = (0..=64)
                            .map(|k| {
                                let theta = k as f32 * std::f32::consts::TAU / 64.;
                                plane.pixel(
                                    r.center
                                        + r.u * (r.radii[0] * theta.cos())
                                        + r.v * (r.radii[1] * theta.sin()),
                                )
                            })
                            .collect();
                        painter.add(egui::Shape::line(points, line));
                        info.push_str(&format!(
                            "   {:.1} mm²",
                            std::f32::consts::PI * r.radii[0] * r.radii[1]
                        ));
                        if let Some(mean) = pane.mark_value {
                            info.push_str(&format!(
                                "   {} {:.2} {}",
                                l.text("均值", "Mean"),
                                mean,
                                vol.units.as_deref().unwrap_or("")
                            ));
                        }
                    }
                    _ => {}
                }
            }
            painter.text(
                rect.left_bottom() + vec2(10., -8.),
                egui::Align2::LEFT_BOTTOM,
                info,
                font,
                p.overlay_text,
            );
        }
        let activate = response.clicked() || response.drag_started() || changed || zoomed;
        if changed {
            pane.outside = false;
        }
        if activate {
            self.active = i;
        }
        if jump {
            self.mode = Mode::Mpr;
            self.tool = Tool::Locate;
            self.active = 0;
        }
        if changed && compare {
            self.sync(side);
        }
        if changed_mark && side == 0 {
            self.clear_curve();
        }
    }
}

fn caption(p: &egui::Painter, pos: Pos2, text: &str) {
    p.text(
        pos,
        egui::Align2::CENTER_CENTER,
        text,
        egui::FontId::monospace(12.),
        Color32::LIGHT_GRAY,
    );
}

// Match the displayed ray and clipping interval. For compositing, pick the first
// sample reaching visible opacity, rather than an arbitrary point behind the surface.
struct RayStyle {
    threshold: f32,
    clip: f32,
    surface: bool,
    width: f32,
    density: f32,
}
fn pick(vol: &Volume, p: Point, n: Point, style: RayStyle) -> Option<Point> {
    let RayStyle {
        threshold: level,
        clip,
        surface,
        width,
        density,
    } = style;
    let q = vol.grid.voxel(p);
    let ray = vol.grid.vector(n);
    let (mut near, mut far) = (f32::NEG_INFINITY, f32::INFINITY);
    for i in 0..3 {
        let hi = (vol.grid.dims[i] - 1) as f32;
        if ray.0[i].abs() < 1e-10 {
            if q.0[i] < 0. || q.0[i] > hi {
                return None;
            }
            continue;
        }
        let a = -q.0[i] / ray.0[i];
        let b = (hi - q.0[i]) / ray.0[i];
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    if near > far {
        return None;
    }
    near = near.max(clip);
    let step = (vol.grid.pitch(n) * 0.75)
        .max((far - near) / 2047.)
        .max(0.001);
    let mut alpha = 0.;
    for i in 0..2048 {
        let t = near + i as f32 * step;
        if t > far + 0.0001 {
            break;
        }
        let at = p + n * t;
        if let Some(value) = vol.sample(at)
            && value >= level
        {
            if surface {
                let mut low = (t - step).max(near);
                let mut high = t;
                for _ in 0..5 {
                    let mid = (low + high) * 0.5;
                    if vol.sample(p + n * mid).is_some_and(|v| v >= level) {
                        high = mid
                    } else {
                        low = mid
                    }
                }
                return Some(p + n * high);
            }
            let intensity = ((value - level) / width.max(1.)).clamp(0., 1.);
            alpha += (1. - alpha) * (1. - (-step * density * (0.1 + intensity)).exp());
            if alpha >= 0.1 {
                return Some(at);
            }
        }
    }
    None
}
