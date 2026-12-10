use super::volume::Point;
use crate::{
    dicom::{Catalog, Stack},
    i18n::Language,
    source::Selection,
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
    pub fn controls(
        &mut self,
        ui: &mut egui::Ui,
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
        let mut delta = 0;
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("◀")
                .on_hover_text(lang.text("上一步", "Previous"))
                .clicked()
            {
                self.play = false;
                delta = -1
            }
            if ui
                .add_enabled(
                    len > 1,
                    egui::Button::new(if self.play {
                        lang.text("暂停", "Pause")
                    } else {
                        lang.text("播放", "Play")
                    }),
                )
                .clicked()
            {
                self.play = !self.play;
                self.last = Instant::now();
            }
            if ui
                .small_button("▶")
                .on_hover_text(lang.text("下一步", "Next"))
                .clicked()
            {
                self.play = false;
                delta = 1
            }
            let settings = ui.add(
                egui::Button::new(lang.text("播放设置", "Playback settings")).right_text(
                    egui::Atom::custom(ui.id().with("cine chevron"), egui::vec2(10., 8.)),
                ),
            );
            let center = egui::pos2(
                settings.rect.right() - ui.spacing().button_padding.x - 5.,
                settings.rect.center().y,
            );
            let stroke = ui.style().interact(&settings).fg_stroke;
            ui.painter().add(egui::Shape::line(
                vec![
                    center + egui::vec2(-3.5, 1.5),
                    center + egui::vec2(0., -2.),
                    center + egui::vec2(3.5, 1.5),
                ],
                stroke,
            ));
            egui::Popup::menu(&settings)
                .align(egui::RectAlign::TOP_START)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(lang.text("方向", "Direction"));
                        ui.selectable_value(&mut self.reverse, false, lang.text("正向", "Forward"));
                        ui.selectable_value(&mut self.reverse, true, lang.text("反向", "Reverse"));
                    });
                    ui.horizontal(|ui| {
                        ui.label(lang.text("速度", "Speed"));
                        ui.spacing_mut().interact_size.y = 18.;
                        ui.add(
                            egui::Slider::new(&mut self.fps, 1.0..=60.0)
                                .integer()
                                .suffix(" fps"),
                        );
                    });
                    ui.separator();
                    ui.checkbox(&mut self.repeat, lang.text("循环播放", "Loop playback"));
                    if timeline.len() > 1 {
                        ui.checkbox(
                            &mut self.temporal,
                            lang.text("固定位置播放时相", "Play phases at this position"),
                        );
                    }
                });
            if temporal {
                ui.label(format!(
                    "{} {}",
                    lang.text("时相", "Phase"),
                    sel.stack(cat).phase.unwrap_or_default()
                ));
            }
        });
        if self.play {
            let interval = Duration::from_secs_f32(1. / self.fps);
            if ready && self.last.elapsed() >= interval {
                delta = if self.reverse { -1 } else { 1 };
                self.last = Instant::now();
            }
            ui.ctx().request_repaint_after(interval);
        }
        if delta == 0 || len < 2 {
            return None;
        }
        let at = if temporal {
            timeline.iter().position(|(_, s)| *s == sel.stack)?
        } else {
            index
        };
        let next = at as isize + delta;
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
            ui.label(lang.text(
                "时相空间位置无法匹配",
                "No matching location in target phase",
            ));
        }
        mapped.map(|i| (target, i))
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
                next = cine.controls(ui, Language::English, cat, sel, index, ready);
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
