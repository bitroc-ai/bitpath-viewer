use crate::{
    i18n::Language,
    render::Camera,
    theme::{self, Palette},
};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Stroke, vec2};

const PHYSICAL: [(f64, &str); 4] = [
    (100., "100 μm"),
    (250., "250 μm"),
    (500., "500 μm"),
    (1000., "1 mm"),
];
const PIXELS: [(f64, &str); 4] = [
    (128., "128 px"),
    (256., "256 px"),
    (512., "512 px"),
    (1024., "1024 px"),
];

pub struct ReferenceGrid {
    pub enabled: bool,
    physical: usize,
    pixels: usize,
}

impl Default for ReferenceGrid {
    fn default() -> Self {
        Self {
            enabled: false,
            physical: 2,
            pixels: 2,
        }
    }
}

impl ReferenceGrid {
    /// Current spacing label, e.g. "1 mm" or "512 px" when the slide has no MPP.
    pub fn spacing_label(&self, calibrated: bool) -> &'static str {
        if calibrated {
            PHYSICAL[self.physical].1
        } else {
            PIXELS[self.pixels].1
        }
    }

    /// Spacing choices for the zoom bar popup; picking one also turns the grid on.
    pub fn spacing_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: Palette,
        lang: Language,
        calibrated: bool,
    ) {
        let (choices, selected) = if calibrated {
            (&PHYSICAL, &mut self.physical)
        } else {
            (&PIXELS, &mut self.pixels)
        };
        ui.set_min_width(132.0);
        if !calibrated {
            ui.label(
                egui::RichText::new(lang.text("未标定 · 按像素", "Uncalibrated · pixels"))
                    .size(11.5)
                    .color(p.text_muted),
            );
        }
        for (i, (_, label)) in choices.iter().enumerate() {
            if theme::selectable_row(ui, p, *selected == i, label).clicked() {
                *selected = i;
                self.enabled = true;
                ui.close();
            }
        }
    }

    fn geometry(&self, mpp: Option<[f64; 2]>) -> ([f64; 2], &'static str) {
        if let Some(mpp) = mpp {
            let (step, label) = PHYSICAL[self.physical];
            (mpp.map(|m| step / m), label)
        } else {
            let (step, label) = PIXELS[self.pixels];
            ([step; 2], label)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        painter: &egui::Painter,
        camera: &Camera,
        rect: Rect,
        size: [f64; 2],
        mpp: Option<[f64; 2]>,
        hover: Option<[f64; 2]>,
        lang: Language,
    ) {
        let (step, label) = self.geometry(mpp);
        let stride = display_stride(step, camera.pixel_scale());
        let [left, top, right, bottom] = camera.visible(rect);
        let view = [
            left.max(0.),
            top.max(0.),
            right.min(size[0]),
            bottom.min(size[1]),
        ];
        if view[2] <= view[0] || view[3] <= view[1] {
            return;
        }
        for axis in 0..2 {
            let spacing = step[axis] * stride;
            let first = (view[axis] / spacing).ceil();
            let last = (view[axis + 2] / spacing).floor();
            for offset in 0..((last - first + 1.).max(0.) as usize) {
                let coordinate = (first + offset as f64) * spacing;
                let mut line = view;
                line[axis] = coordinate;
                line[axis + 2] = coordinate;
                let segment = camera.project(rect, line);
                painter.line_segment(
                    [segment.min, segment.max],
                    Stroke::new(2.0_f32, Color32::from_white_alpha(56)),
                );
                painter.line_segment(
                    [segment.min, segment.max],
                    Stroke::new(1.0_f32, Color32::from_black_alpha(95)),
                );
            }
        }
        let mut text = format!("{} {label}", lang.text("每格", "Cell"));
        if mpp.is_none() {
            text.push_str(lang.text(" · 未标定", " · Uncalibrated"));
        }
        if stride > 1. {
            text.push_str(&match lang {
                Language::Chinese => format!(" · 每 {stride:.0} 格一线"),
                Language::English => format!(" · Line every {stride:.0} cells"),
            });
        }
        if let Some([row, col]) = hover.and_then(|point| cell_at(point, size, step)) {
            text.push_str(&match lang {
                Language::Chinese => format!(" · {row} 行 {col} 列"),
                Language::English => format!(" · Row {row}, Col {col}"),
            });
        }
        let galley = painter.layout_no_wrap(text, FontId::proportional(12.), Color32::WHITE);
        let anchor = rect.right_bottom() - vec2(12., 56.);
        let badge = Align2::RIGHT_BOTTOM.anchor_size(anchor, galley.size());
        painter.rect_filled(badge.expand(3.), 3., Color32::from_black_alpha(180));
        painter.galley(badge.min, galley, Color32::WHITE);
    }
}

fn display_stride(step: [f64; 2], scale: f64) -> f64 {
    let screen_spacing = step[0].min(step[1]) * scale;
    10f64.powf((8. / screen_spacing).log10().ceil().max(0.))
}

fn cell_at([x, y]: [f64; 2], [w, h]: [f64; 2], step: [f64; 2]) -> Option<[u64; 2]> {
    (x >= 0. && x < w && y >= 0. && y < h).then(|| {
        [(y / step[1]).floor() as u64, (x / step[0]).floor() as u64].map(|n| n.saturating_add(1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_preserves_the_address_of_a_tissue_point() {
        let mut camera = Camera::default();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 600.));
        let size = [24000., 16000.];
        let step = [2000., 1000.];
        let tissue = [5321., 2345.];
        let check = |camera: &Camera| {
            let screen = camera
                .project(rect, [tissue[0], tissue[1], tissue[0], tissue[1]])
                .min;
            assert_eq!(
                cell_at(camera.unproject(rect, screen), size, step),
                Some([3, 3])
            );
        };
        camera.fit(rect, size);
        check(&camera);
        camera.zoom(4., rect.center(), rect, size);
        camera.translate(vec2(82., -24.), size, rect);
        check(&camera);
        camera.center_on(tissue, size);
        check(&camera);
    }

    #[test]
    fn spacing_and_address_follow_source_geometry() {
        let grid = ReferenceGrid::default();
        let size = [12000., 8000.];
        let (step, _) = grid.geometry(Some([0.25, 0.5]));
        assert_eq!(step, [2000., 1000.]);
        assert_eq!(cell_at([4000., 999.], size, step), Some([1, 3]));
        assert_eq!(cell_at([12000., 0.], size, step), None);
        assert_eq!(display_stride(step, 0.001), 10.);
        assert_eq!(display_stride(step, 1.), 1.);
        assert_eq!(grid.geometry(None), ([512.; 2], "512 px"));
    }
}
