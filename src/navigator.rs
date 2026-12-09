use crate::{
    i18n::Language,
    render::{Camera, paint_texture},
    theme::Palette,
};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, vec2};

#[derive(Default)]
pub(super) struct Navigator {
    // World coordinates of the main canvas edges, including its margins.
    visible: Option<[f64; 4]>,
    grab: [f64; 2],
}
impl Navigator {
    pub(super) fn update(&mut self, visible: [f64; 4]) -> bool {
        self.visible.replace(visible) != Some(visible)
    }

    pub(super) fn image_is_clipped(&self, [w, h]: [f64; 2]) -> bool {
        self.visible.is_some_and(|[left, top, right, bottom]| {
            left > 0. || top > 0. || right < w || bottom < h
        })
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        camera: &mut Camera,
        size: [f64; 2],
        preview: Option<&egui::TextureHandle>,
        lang: Language,
        p: Palette,
    ) {
        // Follow the image aspect ratio so the card has no empty bands.
        let height = (ui.available_width() * (size[1] / size[0]) as f32).clamp(60., 158.);
        let Some(texture) = preview else {
            let (slot, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            ui.painter().rect_filled(slot, 6., p.surface_control);
            ui.painter().text(
                slot.center(),
                egui::Align2::CENTER_CENTER,
                lang.text("正在生成全景预览…", "Preparing overview…"),
                egui::FontId::proportional(12.),
                p.text_muted,
            );
            return;
        };
        let width = ui.available_width();
        let (slot, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let scale = (width / size[0] as f32).min(slot.height() / size[1] as f32);
        let map = Rect::from_center_size(
            slot.center(),
            vec2(size[0] as f32 * scale, size[1] as f32 * scale),
        );
        let response = ui.interact(
            map,
            ui.id().with("image navigator"),
            Sense::click_and_drag(),
        );
        let painter = ui.painter();
        painter.rect_filled(slot, 6., p.surface_control);
        painter.rect_filled(map, 0., Color32::WHITE);
        paint_texture(painter, texture, map);
        let Some([x0, y0, x1, y1]) = self.visible else {
            return;
        };
        let to_map = |x: f64, y: f64| {
            map.min
                + vec2(
                    (x / size[0]) as f32 * map.width(),
                    (y / size[1]) as f32 * map.height(),
                )
        };
        let to_world = |pos: Pos2| {
            [
                f64::from((pos.x - map.left()) / map.width()) * size[0],
                f64::from((pos.y - map.top()) / map.height()) * size[1],
            ]
        };
        let frame = Rect::from_min_max(to_map(x0, y0), to_map(x1, y1)).intersect(map);
        if frame.is_positive() {
            let painter = painter.with_clip_rect(map);
            painter.rect_stroke(
                frame,
                0.,
                Stroke::new(3.5_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                frame,
                0.,
                Stroke::new(1.8_f32, p.accent),
                StrokeKind::Inside,
            );
            if frame.width().min(frame.height()) < 5. {
                painter.circle_stroke(frame.center(), 4., Stroke::new(1.8_f32, p.accent));
            }
        }
        if response.drag_started() {
            self.grab = [0.; 2];
            if let Some(origin) = ui
                .input(|i| i.pointer.press_origin())
                .filter(|pt| frame.contains(*pt))
            {
                let [x, y] = to_world(origin);
                self.grab = [(x0 + x1) * 0.5 - x, (y0 + y1) * 0.5 - y];
            }
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let [x, y] = to_world(pos);
            if response.clicked() {
                camera.center_on([x, y], size);
            } else if response.dragged() || response.drag_stopped() {
                camera.center_on([x + self.grab[0], y + self.grab[1]], size);
            }
        }
        response
            .on_hover_cursor(egui::CursorIcon::Crosshair)
            .on_hover_text(lang.text(
                "点击定位，拖动视野框平移",
                "Click to center or drag the viewport to pan",
            ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn click_centers_and_off_center_drag_preserves_grab_point() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "overview",
            egui::ColorImage::filled([1, 1], Color32::WHITE),
            Default::default(),
        );
        let size = [1580.; 2];
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(400., 400.));
        let mut camera = Camera::default();
        camera.center_on([790., 790.], [1580.; 2]);
        let mut nav = Navigator::default();
        let mut render = |events| {
            nav.update(camera.visible(canvas));
            let output = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300., 300.))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        nav.show(
                            ui,
                            &mut camera,
                            size,
                            Some(&texture),
                            Language::English,
                            crate::theme::NIGHT_PALETTE,
                        )
                    });
                },
            );
            let map = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
                    _ => None,
                })
                .unwrap();
            (map, camera.visible(canvas))
        };
        let (map, _) = render(vec![]);
        let click = map.center() + vec2(30., -20.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        let (_, bounds) = render(vec![button(click, true), button(click, false)]);
        assert!((bounds[0] - 890.).abs() < 0.01 && (bounds[1] - 390.).abs() < 0.01);
        let grab = click + vec2(10., 5.);
        render(vec![button(grab, true)]);
        let dest = grab + vec2(-24., 12.);
        render(vec![egui::Event::PointerMoved(dest)]);
        let (_, bounds) = render(vec![button(dest, false)]);
        assert!((bounds[0] - 650.).abs() < 0.01 && (bounds[1] - 510.).abs() < 0.01);
        assert!((bounds[2] - bounds[0] - 400.).abs() < 0.01);
    }
}
