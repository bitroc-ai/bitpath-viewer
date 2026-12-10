use super::volume::Point;
use crate::{
    dicom::{Catalog, Stack},
    i18n::Language,
    source::Selection,
    theme::{self, Icon, Palette},
};
use eframe::egui;
use std::time::{Duration, Instant};

pub fn phases(cat: &Catalog, sel: Selection) -> Vec<(i32, usize)> {
    let series = &cat.studies[sel.study].series[sel.series];
    let active = &series.stacks[sel.stack];
    if active.phase.is_none() {
        return Vec::new();
    }
    let mut result: Vec<_> = series
        .stacks
        .iter()
        .enumerate()
        .filter(|(_, s)| s.contrasts == active.contrasts)
        .filter_map(|(i, s)| Some((s.phase?, i)))
        .collect();
    result.sort_unstable();
    result
}
#[derive(Debug, PartialEq)]
pub enum Match {
    Point(Point),
    Outside,
    Unavailable,
}

/// Convert the selected native pixel through patient space, checking actual planes
/// individually so reversed ordering and unequal slice spacing also work.
pub fn match_point(a: &Stack, q: Point, b: &Stack) -> Match {
    let Some(f) = a.frames.get(q.0[2].round() as usize) else {
        return Match::Unavailable;
    };
    let (Some(geo), Some(sp), Some(id)) = (f.geometry, f.patient_spacing, f.reference.as_ref())
    else {
        return Match::Unavailable;
    };
    let point = Point::from(geo.position)
        + Point::from(geo.row) * (q.0[0] * sp[1] as f32)
        + Point::from(geo.col) * (q.0[1] * sp[0] as f32);
    let source_normal = Point::from(geo.row).cross(geo.col.into()).unit();
    let mut nearest = None;
    let mut best = f32::INFINITY;
    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for (i, frame) in b.frames.iter().enumerate() {
        let (Some(g), Some(spacing)) = (frame.geometry, frame.patient_spacing) else {
            return Match::Unavailable;
        };
        let (u, v) = (Point::from(g.row), Point::from(g.col));
        let normal = u.cross(v).unit();
        let alignment = normal.dot(source_normal);
        if frame.reference.as_ref() != Some(id) || alignment.abs() < 0.9962 {
            return Match::Unavailable;
        }
        let d = point - Point::from(g.position);
        let distance = d.dot(normal) * alignment.signum();
        lo = lo.min(distance);
        hi = hi.max(distance);
        if distance.abs() < best {
            best = distance.abs();
            let x = d.dot(u) / spacing[1] as f32;
            let y = d.dot(v) / spacing[0] as f32;
            nearest = (x >= -0.001
                && y >= -0.001
                && x <= frame.size[0] as f32 - 0.999
                && y <= frame.size[1] as f32 - 0.999)
                .then_some(Point([x, y, i as f32]));
        }
    }
    if lo > 0.01 || hi < -0.01 {
        return Match::Outside;
    }
    nearest.map_or(Match::Outside, Match::Point)
}
pub fn nearest(a: &Stack, index: usize, b: &Stack) -> Option<usize> {
    let size = a.frames.get(index)?.size;
    match match_point(
        a,
        Point([
            (size[0] - 1) as f32 * 0.5,
            (size[1] - 1) as f32 * 0.5,
            index as f32,
        ]),
        b,
    ) {
        Match::Point(q) => Some(q.0[2] as usize),
        _ => None,
    }
}
pub struct Cine {
    pub play: bool,
    reverse: bool,
    repeat: bool,
    temporal: bool,
    fps: f32,
    last: Instant,
}
impl Default for Cine {
    fn default() -> Self {
        Self {
            play: false,
            reverse: false,
            repeat: true,
            temporal: false,
            fps: 12.,
            last: Instant::now(),
        }
    }
}
impl Cine {
    /// Playback buttons for the status bar: step back, play or pause, step forward and a
    /// settings popup. Returns the requested step (-1, 0 or 1), including timer ticks.
    pub fn bar(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        lang: Language,
        len: usize,
        phases: bool,
        ready: bool,
    ) -> i32 {
        let mut delta = 0;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_enabled_ui(len > 1, |ui| {
                if theme::small_icon_button(
                    ui,
                    p,
                    Icon::StepBack,
                    lang.text("上一层", "Previous"),
                    false,
                )
                .clicked()
                {
                    self.play = false;
                    delta = -1;
                }
                let (icon, tip) = if self.play {
                    (Icon::Pause, lang.text("暂停", "Pause"))
                } else {
                    (Icon::Play, lang.text("播放", "Play"))
                };
                if theme::small_icon_button(ui, p, icon, tip, self.play).clicked() {
                    self.play = !self.play;
                    self.last = Instant::now();
                }
                if theme::small_icon_button(
                    ui,
                    p,
                    Icon::StepForward,
                    lang.text("下一层", "Next"),
                    false,
                )
                .clicked()
                {
                    self.play = false;
                    delta = 1;
                }
            });
            let settings = theme::small_icon_button(
                ui,
                p,
                Icon::More,
                lang.text("播放设置", "Playback settings"),
                false,
            );
            egui::Popup::menu(&settings)
                .align(egui::RectAlign::TOP_START)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_width(250.);
                    theme::section_title(ui, p, lang.text("播放设置", "Playback"));
                    theme::control_row(ui, p, lang.text("方向", "Direction"), |ui| {
                        let items = [
                            (lang.text("正向", "Forward"), None),
                            (lang.text("反向", "Reverse"), None),
                        ];
                        if let Some(i) = theme::segmented(ui, p, &items, usize::from(self.reverse))
                        {
                            self.reverse = i == 1;
                        }
                    });
                    theme::slider_row(
                        ui,
                        p,
                        lang.text("速度", "Speed"),
                        &mut self.fps,
                        1.0..=60.0,
                        1.0,
                        |v| format!("{v:.0} fps"),
                    );
                    theme::toggle_switch(
                        ui,
                        p,
                        &mut self.repeat,
                        lang.text("循环播放", "Loop playback"),
                    );
                    if phases {
                        theme::toggle_switch(
                            ui,
                            p,
                            &mut self.temporal,
                            lang.text("固定位置播放时相", "Play phases at this position"),
                        );
                    }
                });
        });
        if self.play && len > 1 {
            let interval = Duration::from_secs_f32(1. / self.fps);
            if ready && self.last.elapsed() >= interval {
                delta = if self.reverse { -1 } else { 1 };
                self.last = Instant::now();
            }
            ui.ctx().request_repaint_after(interval);
        }
        delta
    }

    /// Cine for the original image stack: frames, or phases at a fixed position.
    /// Returns the next frame to request.
    #[allow(clippy::too_many_arguments)]
    pub fn controls(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        lang: Language,
        cat: &Catalog,
        sel: Selection,
        index: usize,
        ready: bool,
    ) -> Option<(Selection, usize)> {
        let timeline = phases(cat, sel);
        let temporal = timeline.len() > 1 && self.temporal;
        let len = if temporal {
            timeline.len()
        } else {
            sel.stack(cat).frames.len()
        };
        let delta = self.bar(ui, p, lang, len, timeline.len() > 1, ready);
        if temporal {
            ui.label(
                egui::RichText::new(format!(
                    "{} {}",
                    lang.text("时相", "Phase"),
                    sel.stack(cat).phase.unwrap_or_default()
                ))
                .font(egui::FontId::proportional(12.0))
                .color(p.text_secondary),
            );
        }
        if delta == 0 || len < 2 {
            return None;
        }
        let at = if temporal {
            timeline.iter().position(|(_, s)| *s == sel.stack)?
        } else {
            index
        };
        let next = at as isize + delta as isize;
        if !(0..len as isize).contains(&next) && (!self.repeat || !self.play) {
            self.play = false;
            return None;
        }
        let next = next.rem_euclid(len as isize) as usize;
        if !temporal {
            return Some((sel, next));
        }
        let target = Selection {
            stack: timeline[next].1,
            ..sel
        };
        let mapped = nearest(sel.stack(cat), index, target.stack(cat));
        if mapped.is_none() {
            self.play = false;
            ui.label(
                egui::RichText::new(lang.text(
                    "时相空间位置无法匹配",
                    "No matching location in target phase",
                ))
                .font(egui::FontId::proportional(12.0))
                .color(p.warn_text),
            );
        }
        mapped.map(|i| (target, i))
    }

    pub fn repeat(&self) -> bool {
        self.repeat
    }
}

#[cfg(test)]
pub(super) fn check_playback(cat: &Catalog, sel: Selection) {
    let ctx = egui::Context::default();
    let mut cine = Cine::default();
    let last = sel.stack(cat).frames.len() - 1;
    let mut tick = |reverse: bool, repeat: bool, time: bool, ready: bool, index: usize| {
        cine.play = true;
        cine.reverse = reverse;
        cine.repeat = repeat;
        cine.temporal = time;
        cine.last = Instant::now() - Duration::from_secs(2);
        let mut next = None;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                next = cine.controls(
                    ui,
                    theme::ThemeMode::Night.palette(),
                    Language::English,
                    cat,
                    sel,
                    index,
                    ready,
                );
            });
        });
        (next, cine.play)
    };
    assert_eq!(tick(false, true, false, true, last).0, Some((sel, 0)));
    assert_eq!(tick(true, true, false, true, 0).0, Some((sel, last)));
    assert_eq!(tick(false, false, false, true, last), (None, false));
    assert_eq!(tick(false, true, false, false, last / 2), (None, true));
    let phases = phases(cat, sel);
    if phases.len() > 1 {
        let at = phases.iter().position(|&(_, s)| s == sel.stack).unwrap();
        let target = Selection {
            stack: phases[(at + 1) % phases.len()].1,
            ..sel
        };
        assert_eq!(
            tick(false, true, true, true, last / 2).0,
            Some((target, last / 2))
        );
    }
}
