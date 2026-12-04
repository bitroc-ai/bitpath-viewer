use crate::i18n::Language;
use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Margin, Rect, Response, RichText, Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui,
    WidgetText, pos2, vec2,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Day,
    Night,
}

impl ThemeMode {
    pub fn palette(self) -> Palette {
        match self {
            Self::Day => DAY_PALETTE,
            Self::Night => NIGHT_PALETTE,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub canvas_bg: Color32,
    pub surface_bar: Color32,
    pub surface_panel: Color32,
    pub surface_control: Color32,
    pub surface_popup: Color32,
    pub border_subtle: Color32,
    pub border_control: Color32,
    pub border_hover: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub hover_bg: Color32,
    pub active_bg: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub selected_bg: Color32,
    pub selected_hover_bg: Color32,
    pub selected_border: Color32,
    pub error_text: Color32,
    pub overlay_bg: Color32,
    pub overlay_text: Color32,
    pub overlay_accent: Color32,
}

pub const NIGHT_PALETTE: Palette = Palette {
    dark: true,
    canvas_bg: Color32::from_rgb(11, 14, 20),
    surface_bar: Color32::from_rgb(17, 21, 30),
    surface_panel: Color32::from_rgb(20, 25, 35),
    surface_control: Color32::from_rgb(27, 34, 48),
    surface_popup: Color32::from_rgb(25, 32, 46),
    border_subtle: Color32::from_rgb(35, 43, 58),
    border_control: Color32::from_rgb(44, 54, 73),
    border_hover: Color32::from_rgb(63, 79, 106),
    text_primary: Color32::from_rgb(230, 237, 245),
    text_secondary: Color32::from_rgb(152, 166, 186),
    text_muted: Color32::from_rgb(104, 118, 139),
    hover_bg: Color32::from_rgb(30, 39, 54),
    active_bg: Color32::from_rgb(38, 49, 68),
    accent: Color32::from_rgb(56, 189, 248),
    accent_text: Color32::from_rgb(125, 211, 252),
    selected_bg: Color32::from_rgb(20, 46, 66),
    selected_hover_bg: Color32::from_rgb(26, 57, 81),
    selected_border: Color32::from_rgb(35, 83, 117),
    error_text: Color32::from_rgb(252, 165, 165),
    overlay_bg: Color32::from_rgba_premultiplied(11, 14, 20, 218),
    overlay_text: Color32::from_rgb(236, 242, 249),
    overlay_accent: Color32::from_rgb(125, 211, 252),
};

pub const DAY_PALETTE: Palette = Palette {
    dark: false,
    canvas_bg: Color32::from_rgb(234, 239, 245),
    surface_bar: Color32::from_rgb(248, 250, 252),
    surface_panel: Color32::from_rgb(255, 255, 255),
    surface_control: Color32::from_rgb(241, 245, 249),
    surface_popup: Color32::from_rgb(255, 255, 255),
    border_subtle: Color32::from_rgb(226, 232, 240),
    border_control: Color32::from_rgb(203, 213, 225),
    border_hover: Color32::from_rgb(148, 163, 184),
    text_primary: Color32::from_rgb(15, 23, 42),
    text_secondary: Color32::from_rgb(71, 85, 105),
    text_muted: Color32::from_rgb(133, 148, 168),
    hover_bg: Color32::from_rgb(238, 242, 247),
    active_bg: Color32::from_rgb(226, 232, 240),
    accent: Color32::from_rgb(2, 132, 199),
    accent_text: Color32::from_rgb(3, 105, 161),
    selected_bg: Color32::from_rgb(224, 242, 254),
    selected_hover_bg: Color32::from_rgb(208, 235, 252),
    selected_border: Color32::from_rgb(186, 230, 253),
    error_text: Color32::from_rgb(220, 38, 38),
    overlay_bg: Color32::from_rgba_premultiplied(15, 23, 42, 200),
    overlay_text: Color32::from_rgb(248, 250, 252),
    overlay_accent: Color32::from_rgb(125, 211, 252),
};

pub fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let cjk = "BitPath Sans SC";
    fonts.font_data.insert(
        cjk.to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/BitPathSansSC.otf"
        ))),
    );
    // Use BitPath Sans SC (Noto Sans CJK SC) as the primary proportional font
    // so Chinese, Latin, and numeric glyphs share a consistent weight and baseline.
    if let Some(proportional) = fonts.families.get_mut(&FontFamily::Proportional) {
        proportional.insert(0, cjk.to_owned());
    }
    if let Some(monospace) = fonts.families.get_mut(&FontFamily::Monospace) {
        monospace.push(cjk.to_owned());
    }
    ctx.set_fonts(fonts);
}

pub fn apply_theme(ctx: &Context, mode: ThemeMode) {
    let p = mode.palette();
    ctx.set_theme(if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });

    let mut style = egui::Style::default();
    let mut visuals = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };

    visuals.panel_fill = p.surface_panel;
    visuals.window_fill = p.surface_popup;
    visuals.faint_bg_color = p.surface_control;
    visuals.extreme_bg_color = p.surface_control;
    visuals.code_bg_color = p.surface_control;
    visuals.override_text_color = Some(p.text_primary);
    visuals.hyperlink_color = p.accent_text;
    visuals.warn_fg_color = p.error_text;
    visuals.error_fg_color = p.error_text;

    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.window_shadow = if p.dark {
        Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(96),
        }
    } else {
        Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: Color32::from_black_alpha(24),
        }
    };
    visuals.popup_shadow = visuals.window_shadow;

    visuals.selection.bg_fill = p.selected_bg;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);

    let radius = CornerRadius::same(6);

    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = p.surface_control;
    visuals.widgets.inactive.weak_bg_fill = p.surface_control;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_control);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = radius;
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = p.hover_bg;
    visuals.widgets.hovered.weak_bg_fill = p.hover_bg;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.border_hover);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.active_bg;
    visuals.widgets.active.weak_bg_fill = p.active_bg;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.selected_bg;
    visuals.widgets.open.weak_bg_fill = p.selected_bg;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, p.selected_border);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.accent_text);
    visuals.widgets.open.corner_radius = radius;
    visuals.widgets.open.expansion = 0.0;

    visuals.striped = false;
    visuals.button_frame = true;
    visuals.collapsing_header_frame = false;

    style.visuals = visuals;

    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(14.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(11.5)),
        (TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into();

    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.interact_size = vec2(32.0, 26.0);
    style.spacing.combo_height = 240.0;
    style.spacing.indent = 14.0;
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.interaction.tooltip_delay = 0.35;

    ctx.set_style(style);
}

pub fn toolbar_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_bar)
        .inner_margin(Margin::symmetric(12, 0))
        .stroke(Stroke::NONE)
}

pub fn status_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_bar)
        .inner_margin(Margin::symmetric(12, 0))
        .stroke(Stroke::NONE)
}

fn optical_text_y(rect: Rect, galley: &egui::Galley) -> f32 {
    let bounds = galley.mesh_bounds;
    if bounds.is_positive() {
        (rect.center().y - bounds.center().y).round()
    } else {
        (rect.center().y - galley.size().y * 0.5).round()
    }
}

pub fn sidebar_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_panel)
        .inner_margin(Margin::symmetric(14, 12))
        .stroke(Stroke::NONE)
}

pub fn toolbar_divider(ui: &mut Ui, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 18.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top() + 1.0),
            pos2(rect.center().x, rect.bottom() - 1.0),
        ],
        Stroke::new(1.0_f32, p.border_subtle),
    );
}

pub fn section_divider(ui: &mut Ui, p: Palette) {
    ui.add_space(6.0);
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.left(), rect.center().y),
            pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, p.border_subtle),
    );
    ui.add_space(6.0);
}

pub fn section_title(ui: &mut Ui, p: Palette, title: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(title)
            .font(FontId::proportional(12.5))
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(2.0);
}

pub fn toolbar_button(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    selected: bool,
    enabled: bool,
) -> Response {
    let painter = ui.painter().clone();
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let enabled = ui.is_enabled();
        let font = FontId::proportional(14.0);
        let text_color = if !enabled {
            p.text_secondary
        } else if selected {
            p.accent_text
        } else {
            p.text_primary
        };
        let galley = painter.layout_no_wrap(label.to_owned(), font, text_color);
        let min_width = if label.chars().count() == 1 {
            28.0
        } else {
            0.0
        };
        let desired = vec2((galley.size().x + 20.0).max(min_width), 28.0);
        let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

        if ui.is_rect_visible(rect) {
            let hovered = enabled && response.hovered();
            let active = enabled && response.is_pointer_button_down_on();
            let (fill, stroke) = if !enabled {
                (Color32::TRANSPARENT, Stroke::NONE)
            } else if selected {
                let bg = if active || hovered {
                    p.selected_hover_bg
                } else {
                    p.selected_bg
                };
                (bg, Stroke::new(1.0_f32, p.selected_border))
            } else if active {
                (p.active_bg, Stroke::NONE)
            } else if hovered {
                (p.hover_bg, Stroke::NONE)
            } else {
                (Color32::TRANSPARENT, Stroke::NONE)
            };

            if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
                painter.rect(
                    rect,
                    CornerRadius::same(6),
                    fill,
                    stroke,
                    StrokeKind::Inside,
                );
            }
            let text_pos = pos2(
                (rect.center().x - galley.size().x * 0.5).round(),
                rect.center().y - galley.size().y * 0.5,
            );
            painter.galley(text_pos, galley, text_color);
        }

        if enabled {
            response.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            response
        }
    })
}

#[derive(Clone, Copy)]
enum ToolbarIcon {
    Globe,
    Sun,
    Moon,
}

fn icon_button(ui: &mut Ui, icon: ToolbarIcon, label: &str, p: Palette) -> Response {
    let response = ui.add(
        egui::Button::new("")
            .min_size(vec2(30.0, 28.0))
            .fill(p.surface_control)
            .stroke(Stroke::new(1.0_f32, p.border_subtle))
            .corner_radius(6),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let c = response.rect.center();
    let painter = ui.painter();
    let color = if response.hovered() || response.has_focus() {
        p.accent_text
    } else {
        p.text_primary
    };
    let stroke = Stroke::new(1.4_f32, color);
    match icon {
        ToolbarIcon::Globe => {
            painter.circle_stroke(c, 7.0, stroke);
            painter.add(egui::epaint::EllipseShape::stroke(
                c,
                vec2(3.3, 7.0),
                stroke,
            ));
            painter.line_segment([c - vec2(7.0, 0.0), c + vec2(7.0, 0.0)], stroke);
        }
        ToolbarIcon::Sun => {
            painter.circle_stroke(c, 3.6, stroke);
            for i in 0..8 {
                let ray = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([c + 5.6 * ray, c + 8.0 * ray], stroke);
            }
        }
        ToolbarIcon::Moon => {
            let top = c + vec2(-1.5, -7.0);
            let bottom = c + vec2(6.8, 2.0);
            for points in [
                [top, c + vec2(-13.0, -2.0), c + vec2(-1.0, 16.0), bottom],
                [top, c + vec2(-4.0, -1.0), c + vec2(1.5, 4.0), bottom],
            ] {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    points,
                    false,
                    Color32::TRANSPARENT,
                    stroke,
                ));
            }
        }
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(label)
}

pub fn toolbar_preferences(
    ui: &mut Ui,
    language: &mut Language,
    mode: &mut ThemeMode,
    p: Palette,
) -> bool {
    let (icon, target, hint) = match mode {
        ThemeMode::Day => (
            ToolbarIcon::Moon,
            ThemeMode::Night,
            language.text("切换到夜间模式", "Switch to dark mode"),
        ),
        ThemeMode::Night => (
            ToolbarIcon::Sun,
            ThemeMode::Day,
            language.text("切换到日间模式", "Switch to light mode"),
        ),
    };
    let changed = icon_button(ui, icon, hint, p).clicked();
    if changed {
        *mode = target;
    }
    let globe = icon_button(
        ui,
        ToolbarIcon::Globe,
        language.text("语言 / Language", "Language / 语言"),
        p,
    );
    egui::Popup::menu(&globe).show(|ui| {
        for (value, label) in [
            (Language::Chinese, "简体中文"),
            (Language::English, "English (US)"),
        ] {
            if ui.selectable_value(language, value, label).clicked() {
                ui.close();
            }
        }
    });
    changed
}

pub fn selectable_row(ui: &mut Ui, p: Palette, selected: bool, label: &str) -> Response {
    let width = ui.available_width().max(40.0);
    let desired = vec2(width, 28.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let active = response.is_pointer_button_down_on();
        let (fill, stroke) = if selected {
            let bg = if hovered || active {
                p.selected_hover_bg
            } else {
                p.selected_bg
            };
            (bg, Stroke::new(1.0_f32, p.selected_border))
        } else if active {
            (p.active_bg, Stroke::NONE)
        } else if hovered {
            (p.hover_bg, Stroke::NONE)
        } else {
            (Color32::TRANSPARENT, Stroke::NONE)
        };

        if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
            ui.painter().rect(
                rect,
                CornerRadius::same(6),
                fill,
                stroke,
                StrokeKind::Inside,
            );
        }

        if selected {
            let bar = Rect::from_min_max(
                pos2(rect.left() + 3.0, rect.top() + 6.0),
                pos2(rect.left() + 5.5, rect.bottom() - 6.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), p.accent);
        }

        let text_color = if selected {
            p.accent_text
        } else if hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        let font = FontId::proportional(12.8);
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font, text_color);
        let text_rect = Rect::from_min_max(
            pos2(rect.left() + 12.0, rect.top()),
            pos2(rect.right() - 8.0, rect.bottom()),
        );
        let text_pos = pos2(text_rect.left(), optical_text_y(rect, &galley));
        ui.painter()
            .with_clip_rect(text_rect)
            .galley(text_pos, galley, text_color);
    }

    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn toggle_switch(ui: &mut Ui, p: Palette, value: &mut bool, label: &str) -> Response {
    let width = ui.available_width().max(60.0);
    let desired = vec2(width, 28.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());

    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        if hovered {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(6), p.hover_bg);
        }

        let font = FontId::proportional(13.0);
        let text_color = if *value {
            p.text_primary
        } else {
            p.text_secondary
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font, text_color);
        let text_pos = pos2(rect.left() + 4.0, optical_text_y(rect, &galley));
        ui.painter().galley(text_pos, galley, text_color);

        let track_size = vec2(32.0, 18.0);
        let track_rect = Rect::from_min_size(
            pos2(
                rect.right() - track_size.x - 4.0,
                rect.center().y - track_size.y * 0.5,
            ),
            track_size,
        );
        let anim = ui.ctx().animate_bool_responsive(response.id, *value);
        let track_fill = if *value { p.accent } else { p.border_control };
        ui.painter()
            .rect_filled(track_rect, CornerRadius::same(9), track_fill);

        let knob_radius = 6.5;
        let knob_x = egui::lerp((track_rect.left() + 9.0)..=(track_rect.right() - 9.0), anim);
        let knob_color = if *value || !p.dark {
            Color32::WHITE
        } else {
            Color32::from_rgb(203, 213, 225)
        };
        ui.painter()
            .circle_filled(pos2(knob_x, track_rect.center().y), knob_radius, knob_color);
    }

    response.on_hover_cursor(CursorIcon::PointingHand)
}

pub fn kv_row(ui: &mut Ui, p: Palette, key: &str, value: impl Into<WidgetText>) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(key)
                .font(FontId::proportional(12.5))
                .color(p.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.add(egui::Label::new(value.into()).wrap_mode(egui::TextWrapMode::Truncate));
        });
    });
}

pub fn kv_wrapped(ui: &mut Ui, p: Palette, key: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(
            RichText::new(key)
                .font(FontId::proportional(12.0))
                .color(p.text_muted),
        );
        ui.label(
            RichText::new(value)
                .font(FontId::proportional(12.5))
                .color(p.text_secondary),
        );
    });
}

pub fn control_row(ui: &mut Ui, p: Palette, label: &str, add_control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(FontId::proportional(12.5))
                .color(p.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            add_control(ui);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_icons_stay_right_aligned_and_switch_independently() {
        for width in [720.0, 1260.0] {
            let ctx = Context::default();
            let mut mode = ThemeMode::Night;
            let mut language = Language::Chinese;
            let mut render = |events| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 500.0))),
                    events,
                    ..Default::default()
                };
                let mut right = 0.0;
                let output = ctx.run(input, |ctx| {
                    let palette = mode.palette();
                    egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label("File");
                            right = ui.available_rect_before_wrap().right();
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                toolbar_preferences(ui, &mut language, &mut mode, palette);
                            });
                        });
                    });
                });
                (right, output, language, mode)
            };

            let (right, output, _, _) = render(vec![]);
            let icons: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill == NIGHT_PALETTE.surface_control => Some(r.rect),
                    _ => None,
                })
                .collect();
            let [theme, globe] = icons[..] else {
                panic!("expected two icon buttons")
            };
            assert!((theme.right() - right).abs() <= 1.0);
            assert!(globe.right() <= theme.left() && right - globe.left() < 80.0);
            let click = |pos| {
                [true, false].map(|pressed| egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: egui::Modifiers::NONE,
                })
            };
            let (_, _, lang, mode) = render(click(theme.center()).into());
            assert_eq!((lang, mode), (Language::Chinese, ThemeMode::Day));
            render(click(globe.center()).into());
            let (_, menu, _, _) = render(vec![]);
            let english = menu
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "English (US)" => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("English language menu item");
            let (_, _, lang, mode) = render(click(english).into());
            assert_eq!((lang, mode), (Language::English, ThemeMode::Day));
        }
    }
}
