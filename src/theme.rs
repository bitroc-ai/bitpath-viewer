use crate::i18n::Language;
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions,
    FontFamily, FontId, Margin, Rect, Response, RichText, Sense, Shadow, Stroke, StrokeKind,
    TextStyle, Ui, WidgetText, pos2, vec2,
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

/// Color roles. BitPath green accent; canvas backgrounds are neutral gray so they never bias
/// the perception of stain color.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    pub warn_text: Color32,
    pub error_text: Color32,
    pub overlay_bg: Color32,
    pub overlay_text: Color32,
    pub overlay_accent: Color32,
    pub shadow: Color32,
}

// One neutral gray ramp per theme; brand green appears only in accent and selection roles.
// Elevation reads bottom to top: canvas (recessed) < bars and panels < controls < popups.

pub const NIGHT_PALETTE: Palette = Palette {
    dark: true,
    canvas_bg: Color32::from_rgb(22, 22, 22),
    surface_bar: Color32::from_rgb(34, 34, 34),
    surface_panel: Color32::from_rgb(34, 34, 34),
    surface_control: Color32::from_rgb(48, 48, 48),
    surface_popup: Color32::from_rgb(44, 44, 44),
    border_subtle: Color32::from_rgb(52, 52, 52),
    border_control: Color32::from_rgb(72, 72, 72),
    border_hover: Color32::from_rgb(100, 100, 100),
    text_primary: Color32::from_rgb(236, 236, 236),
    text_secondary: Color32::from_rgb(170, 170, 170),
    text_muted: Color32::from_rgb(122, 122, 122),
    hover_bg: Color32::from_rgb(54, 54, 54),
    active_bg: Color32::from_rgb(62, 62, 62),
    accent: Color32::from_rgb(16, 170, 114),
    accent_text: Color32::from_rgb(86, 210, 160),
    selected_bg: Color32::from_rgb(28, 58, 46),
    selected_hover_bg: Color32::from_rgb(34, 70, 55),
    selected_border: Color32::from_rgb(44, 112, 86),
    warn_text: Color32::from_rgb(236, 176, 92),
    error_text: Color32::from_rgb(244, 134, 134),
    overlay_bg: Color32::from_rgba_premultiplied(12, 12, 12, 200),
    overlay_text: Color32::from_rgb(240, 240, 240),
    overlay_accent: Color32::from_rgb(110, 222, 178),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 120),
};

pub const DAY_PALETTE: Palette = Palette {
    dark: false,
    canvas_bg: Color32::from_rgb(234, 234, 234),
    surface_bar: Color32::from_rgb(248, 248, 248),
    surface_panel: Color32::from_rgb(255, 255, 255),
    surface_control: Color32::from_rgb(241, 241, 241),
    surface_popup: Color32::from_rgb(255, 255, 255),
    border_subtle: Color32::from_rgb(226, 226, 226),
    border_control: Color32::from_rgb(206, 206, 206),
    border_hover: Color32::from_rgb(160, 160, 160),
    text_primary: Color32::from_rgb(28, 28, 28),
    text_secondary: Color32::from_rgb(88, 88, 88),
    text_muted: Color32::from_rgb(140, 140, 140),
    hover_bg: Color32::from_rgb(242, 242, 242),
    active_bg: Color32::from_rgb(230, 230, 230),
    accent: Color32::from_rgb(0, 150, 100),
    accent_text: Color32::from_rgb(0, 112, 74),
    selected_bg: Color32::from_rgb(228, 245, 237),
    selected_hover_bg: Color32::from_rgb(216, 239, 228),
    selected_border: Color32::from_rgb(128, 204, 172),
    warn_text: Color32::from_rgb(190, 108, 20),
    error_text: Color32::from_rgb(208, 52, 52),
    overlay_bg: Color32::from_rgba_premultiplied(16, 16, 16, 190),
    overlay_text: Color32::from_rgb(248, 248, 248),
    overlay_accent: Color32::from_rgb(110, 222, 178),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 28),
};

pub fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let cjk = "BitPath Sans SC";
    fonts.font_data.insert(
        cjk.to_owned(),
        // Noto CJK's ascent sits glyphs ~0.05 em low in egui's row box; lift them back.
        Arc::new(
            FontData::from_static(include_bytes!("../assets/BitPathSansSC.otf")).tweak(
                egui::FontTweak {
                    y_offset_factor: -0.045,
                    ..Default::default()
                },
            ),
        ),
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
    // Keep the native window appearance in sync with the app theme. On macOS this colors the
    // title bar that slides down over the toolbar in full screen; left at the system default it
    // can flash a white strip over a dark toolbar.
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if p.dark {
        egui::SystemTheme::Dark
    } else {
        egui::SystemTheme::Light
    }));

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
    visuals.warn_fg_color = p.warn_text;
    visuals.error_fg_color = p.error_text;

    visuals.window_corner_radius = CornerRadius::same(R_LG);
    visuals.menu_corner_radius = CornerRadius::same(R_MD);
    visuals.window_stroke = hairline_edge(p);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: p.shadow,
    };
    visuals.popup_shadow = shadow(p);

    visuals.selection.bg_fill = p.selected_bg;
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, p.accent_text);

    let radius = CornerRadius::same(R_SM);

    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.weak_bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_secondary);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.expansion = 0.0;

    // Controls are filled, not outlined: fewer 1px borders keep the viewer calm.
    for (w, fill, stroke, fg) in [
        (
            &mut visuals.widgets.inactive,
            p.surface_control,
            Color32::TRANSPARENT,
            p.text_primary,
        ),
        (
            &mut visuals.widgets.hovered,
            p.hover_bg,
            p.border_subtle,
            p.text_primary,
        ),
        (
            &mut visuals.widgets.active,
            p.active_bg,
            p.selected_border,
            p.text_primary,
        ),
        (
            &mut visuals.widgets.open,
            p.selected_bg,
            Color32::TRANSPARENT,
            p.accent_text,
        ),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, stroke);
        w.fg_stroke = Stroke::new(1.2_f32, fg);
        w.corner_radius = radius;
        w.expansion = 0.0;
    }

    visuals.striped = false;
    visuals.button_frame = true;
    visuals.collapsing_header_frame = false;

    style.visuals = visuals;

    style.text_styles = [
        (TextStyle::Heading, FontId::proportional(15.0)),
        (TextStyle::Body, FontId::proportional(13.0)),
        (TextStyle::Button, FontId::proportional(13.0)),
        (TextStyle::Small, FontId::proportional(11.0)),
        (TextStyle::Monospace, FontId::monospace(12.5)),
    ]
    .into();

    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.menu_margin = Margin::same(6);
    style.spacing.interact_size = vec2(32.0, 28.0);
    style.spacing.combo_height = 240.0;
    style.spacing.indent = 14.0;
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.interaction.tooltip_delay = 0.35;

    ctx.set_style(style);
}

// ---------------------------------------------------------------------------------------------
// Tokens: radius 6 / 8 / 12, spacing on a 4pt grid, type 11 / 12 / 13 / 15.

pub const R_SM: u8 = 6;
pub const R_MD: u8 = 8;
pub const R_LG: u8 = 12;
/// Height shared by every floating control along the canvas edge.
pub const CONTROL_H: f32 = 40.0;
/// Inset of floating controls from the canvas edge.
pub const EDGE: f32 = 12.0;

pub fn shadow(p: Palette) -> Shadow {
    Shadow {
        offset: [0, 2],
        blur: 14,
        spread: 0,
        color: p.shadow,
    }
}

fn hairline_edge(p: Palette) -> Stroke {
    Stroke::new(
        1.0_f32,
        if p.dark {
            Color32::from_white_alpha(16)
        } else {
            Color32::from_black_alpha(14)
        },
    )
}

/// Floating cards share one look: rounded, soft shadow, hairline edge.
pub fn surface(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_popup)
        .inner_margin(4)
        .corner_radius(R_LG)
        .stroke(hairline_edge(p))
        .shadow(shadow(p))
}

/// Painter version of [`surface`] for controls drawn directly on the canvas.
pub fn card(painter: &egui::Painter, p: Palette, rect: Rect) {
    painter.add(shadow(p).as_shape(rect, R_LG));
    painter.rect(
        rect,
        R_LG,
        p.surface_popup,
        hairline_edge(p),
        StrokeKind::Inside,
    );
}

pub fn toolbar_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_bar)
        .inner_margin(Margin::symmetric(10, 0))
        .stroke(Stroke::NONE)
}

pub fn status_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_bar)
        .inner_margin(Margin::symmetric(12, 0))
        .stroke(Stroke::NONE)
}

/// Vertical origin that centers text on `rect.center().y`. Alphanumeric/CJK labels measure a
/// fixed cap glyph ("H") so sibling labels share one baseline whether or not a word contains
/// descenders ("Original", "Compare" vs "MPR", "3D"); standalone symbol glyphs ("+", "−") center
/// their own ink bounds on the button midline.
fn optical_text_y(
    painter: &egui::Painter,
    rect: Rect,
    font: &FontId,
    galley: &egui::Galley,
) -> f32 {
    if galley.text().chars().any(char::is_alphanumeric) {
        let cap = painter.layout_no_wrap("H".to_owned(), font.clone(), Color32::WHITE);
        if cap.mesh_bounds.is_positive() {
            return (rect.center().y - cap.mesh_bounds.center().y).round();
        }
    }
    let bounds = galley.mesh_bounds;
    if bounds.is_positive() {
        (rect.center().y - bounds.center().y).round()
    } else {
        (rect.center().y - galley.size().y * 0.5).round()
    }
}

/// Paint text optically centered on `rect.center().y`, starting at `x` (or centered when None).
pub fn optical_text(
    painter: &egui::Painter,
    rect: Rect,
    x: Option<f32>,
    text: String,
    font: FontId,
    color: Color32,
) {
    let galley = painter.layout_no_wrap(text, font.clone(), color);
    let y = optical_text_y(painter, rect, &font, &galley);
    let left = x.unwrap_or((rect.center().x - galley.size().x * 0.5).round());
    painter.galley(pos2(left, y), galley, color);
}

pub fn sidebar_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_panel)
        .inner_margin(Margin {
            left: 16,
            right: 14,
            top: 6,
            bottom: 12,
        })
        .stroke(Stroke::NONE)
}

pub fn toolbar_divider(ui: &mut Ui, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.center().x, rect.top() + 1.0),
            pos2(rect.center().x, rect.bottom() - 1.0),
        ],
        Stroke::new(1.0_f32, p.border_subtle),
    );
}

pub fn section_divider(ui: &mut Ui, p: Palette) {
    ui.add_space(8.0);
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.border_subtle);
    ui.add_space(2.0);
}

/// Section caption inside side panels: small, muted, generous space above.
pub fn section_title(ui: &mut Ui, p: Palette, title: &str) {
    ui.add_space(10.0);
    ui.label(
        RichText::new(title)
            .font(FontId::proportional(12.0))
            .strong()
            .color(p.text_muted),
    );
    ui.add_space(2.0);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Close,
    RightPanel,
    Chevron(bool),
    Info,
    Globe,
    Sun,
    Moon,
    File,
    Folder,
    Clock,
    Image,
    Grid,
    Play,
    Pause,
    StepBack,
    StepForward,
    Crosshair,
    Ruler,
    Ellipse,
    Link,
    More,
}

pub fn paint_icon(painter: &egui::Painter, o: egui::Pos2, icon: Icon, c: Color32) {
    let st = Stroke::new(1.4_f32, c);
    let pt = |x: f32, y: f32| o + vec2(x, y);
    let line = |pts: Vec<egui::Pos2>| {
        painter.add(egui::Shape::line(pts, st));
    };
    match icon {
        Icon::Close => {
            painter.line_segment([pt(-4.5, -4.5), pt(4.5, 4.5)], st);
            painter.line_segment([pt(4.5, -4.5), pt(-4.5, 4.5)], st);
        }
        Icon::RightPanel => {
            painter.rect_stroke(
                Rect::from_center_size(o, vec2(15.0, 12.0)),
                2.5,
                st,
                StrokeKind::Middle,
            );
            painter.line_segment([pt(2.0, -6.0), pt(2.0, 6.0)], st);
        }
        Icon::Chevron(open) => {
            if open {
                line(vec![pt(-3.5, -1.5), pt(0.0, 2.0), pt(3.5, -1.5)]);
            } else {
                line(vec![pt(-1.5, -3.5), pt(2.0, 0.0), pt(-1.5, 3.5)]);
            }
        }
        Icon::Info => {
            painter.circle_stroke(o, 6.0, st);
            painter.line_segment([pt(0.0, -0.5), pt(0.0, 3.5)], st);
            painter.circle_filled(pt(0.0, -3.0), 0.9, c);
        }
        Icon::Globe => {
            painter.circle_stroke(o, 7.0, st);
            painter.add(egui::epaint::EllipseShape::stroke(o, vec2(3.3, 7.0), st));
            painter.line_segment([pt(-7.0, 0.0), pt(7.0, 0.0)], st);
        }
        Icon::Sun => {
            painter.circle_stroke(o, 3.6, st);
            for i in 0..8 {
                let ray = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([o + 5.6 * ray, o + 8.0 * ray], st);
            }
        }
        Icon::Moon => {
            let top = pt(-1.5, -7.0);
            let bottom = pt(6.8, 2.0);
            for points in [
                [top, pt(-13.0, -2.0), pt(-1.0, 16.0), bottom],
                [top, pt(-4.0, -1.0), pt(1.5, 4.0), bottom],
            ] {
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                    points,
                    false,
                    Color32::TRANSPARENT,
                    st,
                ));
            }
        }
        // File and folder share one optical box (~12 pt tall) so they balance side by side.
        Icon::File => line(vec![
            pt(1.5, -6.0),
            pt(-4.5, -6.0),
            pt(-4.5, 6.0),
            pt(4.5, 6.0),
            pt(4.5, -3.0),
            pt(1.5, -6.0),
            pt(1.5, -3.0),
            pt(4.5, -3.0),
        ]),
        Icon::Folder => line(vec![
            pt(-6.5, 5.5),
            pt(-6.5, -5.5),
            pt(-2.0, -5.5),
            pt(-0.5, -3.5),
            pt(6.5, -3.5),
            pt(6.5, 5.5),
            pt(-6.5, 5.5),
        ]),
        Icon::Clock => {
            painter.circle_stroke(o, 6.5, st);
            line(vec![pt(0.0, -3.5), pt(0.0, 0.0), pt(2.8, 1.8)]);
        }
        Icon::Image => {
            painter.rect_stroke(
                Rect::from_center_size(o, vec2(15.0, 12.0)),
                2.0,
                st,
                StrokeKind::Middle,
            );
            line(vec![
                pt(-6.0, 4.0),
                pt(-2.0, 0.0),
                pt(1.0, 3.0),
                pt(3.0, 1.0),
                pt(6.0, 4.0),
            ]);
            painter.circle_filled(pt(3.0, -2.5), 1.3, c);
        }
        Icon::Grid => {
            painter.rect_stroke(
                Rect::from_center_size(o, vec2(13.0, 13.0)),
                2.0,
                st,
                StrokeKind::Middle,
            );
            for d in [-2.2, 2.2] {
                painter.line_segment([pt(d, -6.5), pt(d, 6.5)], st);
                painter.line_segment([pt(-6.5, d), pt(6.5, d)], st);
            }
        }
        Icon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![pt(-3.5, -5.5), pt(5.5, 0.0), pt(-3.5, 5.5)],
                c,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for x in [-2.5, 2.5] {
                painter.rect_filled(Rect::from_center_size(pt(x, 0.0), vec2(2.4, 10.0)), 1.0, c);
            }
        }
        Icon::StepBack | Icon::StepForward => {
            let s = if icon == Icon::StepBack { -1.0 } else { 1.0 };
            painter.add(egui::Shape::convex_polygon(
                if s > 0.0 {
                    vec![pt(-4.0, -4.5), pt(3.0, 0.0), pt(-4.0, 4.5)]
                } else {
                    vec![pt(4.0, -4.5), pt(4.0, 4.5), pt(-3.0, 0.0)]
                },
                c,
                Stroke::NONE,
            ));
            painter.rect_filled(
                Rect::from_center_size(pt(4.5 * s, 0.0), vec2(1.8, 9.0)),
                0.8,
                c,
            );
        }
        Icon::Crosshair => {
            painter.circle_stroke(o, 4.5, st);
            for (a, b) in [
                (pt(0.0, -7.5), pt(0.0, -2.5)),
                (pt(0.0, 2.5), pt(0.0, 7.5)),
                (pt(-7.5, 0.0), pt(-2.5, 0.0)),
                (pt(2.5, 0.0), pt(7.5, 0.0)),
            ] {
                painter.line_segment([a, b], st);
            }
        }
        Icon::Ruler => {
            painter.line_segment([pt(-6.0, 4.0), pt(6.0, -4.0)], st);
            for (x, y) in [(-6.0, 4.0), (6.0, -4.0)] {
                painter.line_segment([pt(x - 1.6, y - 2.4), pt(x + 1.6, y + 2.4)], st);
            }
        }
        Icon::Ellipse => {
            painter.add(egui::epaint::EllipseShape::stroke(o, vec2(7.0, 4.8), st));
            painter.circle_filled(o, 1.1, c);
        }
        Icon::Link => {
            for (x, y) in [(-2.4, 1.6), (2.4, -1.6)] {
                painter.add(egui::Shape::Rect(egui::epaint::RectShape::stroke(
                    Rect::from_center_size(pt(x, y), vec2(7.5, 5.0)),
                    2.5,
                    st,
                    StrokeKind::Middle,
                )));
            }
        }
        Icon::More => {
            for x in [-4.5, 0.0, 4.5] {
                painter.circle_filled(pt(x, 0.0), 1.4, c);
            }
        }
    }
}

/// Compact icon button for the 26 pt status bar.
pub fn small_icon_button(
    ui: &mut Ui,
    p: Palette,
    icon: Icon,
    tip: &str,
    selected: bool,
) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    let enabled = ui.is_enabled();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(r, R_SM, p.selected_bg);
    } else if enabled && res.is_pointer_button_down_on() {
        painter.rect_filled(r, R_SM, p.active_bg);
    } else if enabled && res.hovered() {
        painter.rect_filled(r, R_SM, p.hover_bg);
    }
    let c = if !enabled {
        p.text_muted.gamma_multiply(0.55)
    } else if selected {
        p.accent_text
    } else if res.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    paint_icon(painter, r.center(), icon, c);
    let res = if enabled {
        res.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        res
    };
    res.on_hover_text(tip).on_disabled_hover_text(tip)
}

/// Segmented control: one recessed pill holding mutually exclusive choices. Each item is
/// `(label, disabled_reason)`; a disabled segment explains itself on hover. Returns the newly
/// chosen index.
pub fn segmented(
    ui: &mut Ui,
    p: Palette,
    items: &[(&str, Option<&str>)],
    selected: usize,
) -> Option<usize> {
    let font = FontId::proportional(12.5);
    let widths: Vec<f32> = items
        .iter()
        .map(|(label, _)| {
            ui.painter()
                .layout_no_wrap((*label).to_owned(), font.clone(), p.text_primary)
                .size()
                .x
                + 16.0
        })
        .collect();
    let pad = 2.0;
    let size = vec2(widths.iter().sum::<f32>() + pad * 2.0, 26.0);
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(outer, R_SM + 1, p.surface_control);
    let mut chosen = None;
    let mut x = outer.left() + pad;
    for (i, ((label, reason), w)) in items.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + pad), vec2(*w, size.y - pad * 2.0));
        x += w;
        let enabled = ui.is_enabled() && reason.is_none();
        let res = ui.interact(
            r,
            ui.id().with(("segment", i, *label)),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let on = i == selected;
        let painter = ui.painter();
        if on {
            painter.rect_filled(r, R_SM, p.selected_bg);
        } else if enabled && res.hovered() {
            painter.rect_filled(r, R_SM, p.hover_bg);
        }
        let fg = if !enabled {
            p.text_muted.gamma_multiply(0.6)
        } else if on {
            p.accent_text
        } else if res.hovered() {
            p.text_primary
        } else {
            p.text_secondary
        };
        optical_text(painter, r, None, (*label).to_owned(), font.clone(), fg);
        if let Some(reason) = reason {
            res.on_hover_text(*reason);
        } else if res.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
            chosen = Some(i);
        }
    }
    chosen
}

/// The one slider style in the app: a thin rail with an accent fill and a round knob.
/// Returns the response and the new position in 0..=1 while clicked or dragged.
pub fn rail(ui: &mut Ui, p: Palette, width: f32, t: f32) -> (Response, Option<f32>) {
    let (track, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::click_and_drag());
    let rail = track.shrink2(vec2(6.0, 0.0));
    let t = t.clamp(0.0, 1.0);
    let x = egui::lerp(rail.x_range(), t);
    let y = rail.center().y;
    let enabled = ui.is_enabled();
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_min_max(pos2(rail.left(), y - 1.5), pos2(rail.right(), y + 1.5)),
        1.5,
        p.border_control,
    );
    painter.rect_filled(
        Rect::from_min_max(pos2(rail.left(), y - 1.5), pos2(x, y + 1.5)),
        1.5,
        if enabled { p.accent } else { p.text_muted },
    );
    let hot = enabled && (response.hovered() || response.dragged());
    painter.circle(
        pos2(x, y),
        if hot { 6.0 } else { 5.0 },
        if p.dark {
            Color32::from_gray(235)
        } else {
            Color32::WHITE
        },
        Stroke::new(1.0_f32, p.border_hover),
    );
    let next = if enabled && (response.clicked() || response.dragged()) {
        response
            .interact_pointer_pos()
            .map(|pos| ((pos.x - rail.left()) / rail.width()).clamp(0.0, 1.0))
    } else {
        None
    };
    let response = if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    };
    (response, next)
}

/// Labeled slider row for side panels and popups: `label  ──●──  value unit`.
/// The value reads in human units via `format`; the wheel nudges by `step`.
pub fn slider_row(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    format: impl Fn(f32) -> String,
) -> Response {
    let (lo, hi) = (*range.start(), *range.end());
    let before = *value;
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let label_w = 52.0;
        let (lr, _) = ui.allocate_exact_size(vec2(label_w, 20.0), Sense::hover());
        optical_text(
            ui.painter(),
            lr,
            Some(lr.left()),
            label.to_owned(),
            FontId::proportional(12.5),
            p.text_secondary,
        );
        let value_w = 64.0;
        let width = (ui.available_width() - value_w - 8.0).max(60.0);
        let t = if hi > lo {
            (*value - lo) / (hi - lo)
        } else {
            0.0
        };
        let (response, next) = rail(ui, p, width, t);
        if let Some(t) = next {
            let raw = lo + t * (hi - lo);
            *value = if step > 0.0 {
                (lo + ((raw - lo) / step).round() * step).clamp(lo, hi)
            } else {
                raw
            };
        }
        if response.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy.abs() > 0.5 && step > 0.0 {
                *value = (*value + step * dy.signum()).clamp(lo, hi);
            }
        }
        let (vr, _) = ui.allocate_exact_size(vec2(value_w, 20.0), Sense::hover());
        let text = format(*value);
        let galley =
            ui.painter()
                .layout_no_wrap(text.clone(), FontId::monospace(12.0), p.text_primary);
        optical_text(
            ui.painter(),
            vr,
            Some(vr.right() - galley.size().x),
            text,
            FontId::monospace(12.0),
            p.text_primary,
        );
        out = Some(response);
    });
    let mut response = out.expect("slider row");
    if *value != before {
        response.mark_changed();
    }
    response
}

/// Small rounded choice chip, used for presets beside a slider.
pub fn chip(ui: &mut Ui, p: Palette, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(12.0);
    let w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.text_primary)
        .size()
        .x;
    let (r, res) = ui.allocate_exact_size(vec2(w + 18.0, 24.0), Sense::click());
    let hover = res.hovered();
    let painter = ui.painter();
    painter.rect_filled(
        r,
        12.0,
        if selected {
            p.selected_bg
        } else if hover {
            p.hover_bg
        } else {
            p.surface_control
        },
    );
    optical_text(
        painter,
        r,
        None,
        label.to_owned(),
        font,
        if selected {
            p.accent_text
        } else {
            p.text_secondary
        },
    );
    res.on_hover_cursor(CursorIcon::PointingHand)
}

/// Secondary toolbar under the main toolbar: same height rhythm, panel surface.
pub fn strip_frame(p: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(p.surface_panel)
        .inner_margin(Margin::symmetric(10, 0))
        .stroke(Stroke::NONE)
}

/// Square icon button. `selected` draws the tinted state used by panel toggles.
pub fn icon_button(ui: &mut Ui, p: Palette, icon: Icon, tip: &str, selected: bool) -> Response {
    let (r, res) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    let enabled = ui.is_enabled();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(r, R_SM, p.selected_bg);
    } else if enabled && res.is_pointer_button_down_on() {
        painter.rect_filled(r, R_SM, p.active_bg);
    } else if enabled && res.hovered() {
        painter.rect_filled(r, R_SM, p.hover_bg);
    }
    let c = if !enabled {
        p.text_muted.gamma_multiply(0.55)
    } else if selected {
        p.accent_text
    } else if res.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    paint_icon(painter, r.center(), icon, c);
    let res = if enabled {
        res.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        res
    };
    res.on_hover_text(tip).on_disabled_hover_text(tip)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Solid brand green: the one main action in a view.
    Primary,
    /// Surface fill with a hairline border; pairs with a primary button at the same size.
    Secondary,
    /// No container until hovered: toolbar buttons.
    Ghost,
}

/// Text button with an optional leading icon and optional trailing chevron.
pub fn text_button(
    ui: &mut Ui,
    p: Palette,
    icon: Option<Icon>,
    text: &str,
    kind: ButtonKind,
    chevron: bool,
) -> Response {
    let primary = kind == ButtonKind::Primary;
    let enabled = ui.is_enabled();
    let font = FontId::proportional(13.0);
    let width = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), p.text_primary)
        .size()
        .x;
    let lead = if icon.is_some() { 22.0 } else { 0.0 };
    let trail = if chevron { 16.0 } else { 0.0 };
    let size = vec2(width + lead + trail + 22.0, 28.0);
    let (r, res) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter();
    let down = enabled && res.is_pointer_button_down_on();
    let hover = enabled && res.hovered();
    let (fill, fg) = match (primary, enabled) {
        (true, true) => (
            if down {
                p.accent_text
            } else if hover {
                p.accent.gamma_multiply(0.9)
            } else {
                p.accent
            },
            Color32::WHITE,
        ),
        (_, false) => (Color32::TRANSPARENT, p.text_muted),
        (false, true) => (
            if down {
                p.active_bg
            } else if hover {
                p.hover_bg
            } else if kind == ButtonKind::Secondary {
                p.surface_popup
            } else {
                Color32::TRANSPARENT
            },
            p.text_primary,
        ),
    };
    painter.rect_filled(r, R_SM, fill);
    if kind == ButtonKind::Secondary {
        painter.rect_stroke(
            r,
            R_SM,
            Stroke::new(
                1.0_f32,
                if hover {
                    p.border_hover
                } else {
                    p.border_control
                },
            ),
            StrokeKind::Inside,
        );
    }
    let mut x = r.left() + 11.0;
    if let Some(icon) = icon {
        paint_icon(painter, pos2(x + 7.0, r.center().y), icon, fg);
        x += lead;
    }
    optical_text(painter, r, Some(x), text.to_owned(), font, fg);
    if chevron {
        paint_icon(
            painter,
            pos2(r.right() - 14.0, r.center().y),
            Icon::Chevron(true),
            if primary { fg } else { p.text_secondary },
        );
    }
    if enabled {
        res.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        res
    }
}

/// Format or count badge: small rounded pill.
pub fn badge(ui: &mut Ui, p: Palette, text: impl Into<String>) -> Response {
    let text = text.into();
    let font = FontId::proportional(11.0);
    let width = ui
        .painter()
        .layout_no_wrap(text.clone(), font.clone(), p.text_secondary)
        .size()
        .x;
    let (r, res) = ui.allocate_exact_size(vec2(width + 14.0, 19.0), Sense::hover());
    ui.painter().rect_filled(r, 9.5, p.surface_control);
    optical_text(ui.painter(), r, None, text, font, p.text_secondary);
    res
}

/// Truncate in the middle so identifiers keep both prefix and suffix visible.
pub fn middle_ellipsis(painter: &egui::Painter, text: &str, font: &FontId, width: f32) -> String {
    let fits = |s: &str| {
        painter
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
            .size()
            .x
            <= width
    };
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |keep: usize| {
        let tail = keep / 2;
        let head = keep - tail;
        let mut s: String = chars[..head].iter().collect();
        s.push('…');
        s.extend(&chars[chars.len() - tail..]);
        s
    };
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&cut(mid)) {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    cut(lo)
}

/// Popup menu item: icon, label, right-aligned hint (shortcut or detail).
pub fn menu_item(ui: &mut Ui, p: Palette, icon: Option<Icon>, label: &str, hint: &str) -> Response {
    let enabled = ui.is_enabled();
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let painter = ui.painter();
    let hover = enabled && res.hovered();
    if hover {
        painter.rect_filled(r, R_SM, p.hover_bg);
    }
    let fg = if !enabled {
        p.text_muted
    } else if hover {
        p.text_primary
    } else {
        p.text_secondary
    };
    let mut x = r.left() + 10.0;
    if let Some(icon) = icon {
        paint_icon(painter, pos2(x + 7.0, r.center().y), icon, fg);
        x += 24.0;
    }
    let hint_w = if hint.is_empty() {
        0.0
    } else {
        let hint_font = FontId::proportional(11.5);
        let g = painter.layout_no_wrap(hint.to_owned(), hint_font.clone(), p.text_muted);
        let y = optical_text_y(painter, r, &hint_font, &g);
        let w = g.size().x;
        painter.galley(pos2(r.right() - 10.0 - w, y), g, p.text_muted);
        w + 16.0
    };
    let font = FontId::proportional(13.0);
    let shown = middle_ellipsis(painter, label, &font, r.right() - 10.0 - hint_w - x);
    optical_text(
        painter,
        r,
        Some(x),
        shown,
        font,
        if enabled {
            p.text_primary
        } else {
            p.text_muted
        },
    );
    if enabled {
        res.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        res
    }
}

pub fn toolbar_preferences(
    ui: &mut Ui,
    language: &mut Language,
    mode: &mut ThemeMode,
    p: Palette,
) -> (bool, [Rect; 2]) {
    let (icon, target, hint) = match mode {
        ThemeMode::Day => (
            Icon::Moon,
            ThemeMode::Night,
            language.text("切换到夜间模式", "Switch to dark mode"),
        ),
        ThemeMode::Night => (
            Icon::Sun,
            ThemeMode::Day,
            language.text("切换到日间模式", "Switch to light mode"),
        ),
    };
    let theme = icon_button(ui, p, icon, hint, false);
    let changed = theme.clicked();
    if changed {
        *mode = target;
    }
    let globe = icon_button(
        ui,
        p,
        Icon::Globe,
        language.text("语言 / Language", "Language / 语言"),
        false,
    );
    egui::Popup::menu(&globe).show(|ui| {
        ui.set_min_width(150.0);
        for (value, label) in [
            (Language::Chinese, "简体中文"),
            (Language::English, "English (US)"),
        ] {
            if selectable_row(ui, p, *language == value, label).clicked() {
                *language = value;
                ui.close();
            }
        }
    });
    (changed, [theme.rect, globe.rect])
}

/// Selectable list row. Selection is a tint plus accent text: no bars, no borders.
pub fn selectable_row(ui: &mut Ui, p: Palette, selected: bool, label: &str) -> Response {
    let width = ui.available_width().max(40.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let fill = if selected {
            if hovered {
                p.selected_hover_bg
            } else {
                p.selected_bg
            }
        } else if response.is_pointer_button_down_on() {
            p.active_bg
        } else if hovered {
            p.hover_bg
        } else {
            Color32::TRANSPARENT
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(R_SM), fill);
        let text_color = if selected {
            p.accent_text
        } else if hovered {
            p.text_primary
        } else {
            p.text_secondary
        };
        let font = FontId::proportional(13.0);
        let shown = middle_ellipsis(ui.painter(), label, &font, rect.width() - 20.0);
        optical_text(
            ui.painter(),
            rect,
            Some(rect.left() + 10.0),
            shown,
            font,
            text_color,
        );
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
                .rect_filled(rect, CornerRadius::same(R_SM), p.hover_bg);
        }

        let font = FontId::proportional(13.0);
        let text_color = if *value {
            p.text_primary
        } else {
            p.text_secondary
        };
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), font.clone(), text_color);
        let y = optical_text_y(ui.painter(), rect, &font, &galley);
        let text_pos = pos2(rect.left() + 4.0, y);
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

// ---------------------------------------------------------------------------------------------
// Canvas controls

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomAction {
    Fit,
    Actual,
    Out,
    In,
}

/// Width of the optional grid segment at the right end of the zoom bar:
/// divider, toggle and (outside compact mode) the spacing menu.
fn grid_segment_width(compact: bool) -> f32 {
    if compact { 42.0 } else { 108.0 }
}

pub fn zoom_bar_width(compact: bool, grid: bool) -> f32 {
    let base = if compact { 92.0 } else { 236.0 };
    if grid {
        base + grid_segment_width(compact)
    } else {
        base
    }
}

/// Grid segment drawn inside a zoom bar sized with `zoom_bar_width(compact, true)`.
/// Returns the toggle and, outside compact mode, the spacing menu button for a popup anchor.
pub fn zoom_bar_grid(
    ui: &Ui,
    p: Palette,
    bar: Rect,
    compact: bool,
    enabled: bool,
    spacing: &str,
    tips: [&str; 2],
) -> (Response, Option<Response>) {
    let x0 = bar.right() - 4.0 - grid_segment_width(compact);
    let divider_x = x0 + 4.0;
    ui.painter().line_segment(
        [
            pos2(divider_x, bar.top() + 12.0),
            pos2(divider_x, bar.bottom() - 12.0),
        ],
        Stroke::new(1.0_f32, p.border_subtle),
    );
    let h = CONTROL_H - 8.0;
    let toggle_rect = Rect::from_min_size(pos2(x0 + 8.0, bar.top() + 4.0), vec2(34.0, h));
    let toggle = ui
        .interact(
            toggle_rect,
            ui.id().with("grid-toggle"),
            Sense::click_and_drag(),
        )
        .on_hover_text(tips[0]);
    let fill = if enabled {
        Some(if toggle.hovered() {
            p.selected_hover_bg
        } else {
            p.selected_bg
        })
    } else if toggle.hovered() {
        Some(p.hover_bg)
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(toggle_rect, R_MD, fill);
    }
    let ink = if enabled {
        p.accent_text
    } else if toggle.hovered() {
        p.text_primary
    } else {
        p.text_secondary
    };
    paint_icon(ui.painter(), toggle_rect.center(), Icon::Grid, ink);
    if toggle.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if compact {
        return (toggle, None);
    }

    let menu_rect =
        Rect::from_min_size(pos2(toggle_rect.right(), toggle_rect.top()), vec2(66.0, h));
    let menu = ui
        .interact(
            menu_rect,
            ui.id().with("grid-spacing"),
            Sense::click_and_drag(),
        )
        .on_hover_text(tips[1]);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&menu));
    if menu.hovered() || open {
        ui.painter().rect_filled(menu_rect, R_MD, p.hover_bg);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fg = if menu.hovered() || open {
        p.text_primary
    } else {
        p.text_secondary
    };
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(spacing.to_owned(), font.clone(), fg);
    let y = optical_text_y(ui.painter(), menu_rect, &font, &galley);
    let chevron_w = 12.0;
    let left = (menu_rect.center().x - (galley.size().x + chevron_w) * 0.5).round();
    let text_right = left + galley.size().x;
    ui.painter().galley(pos2(left, y), galley, fg);
    // Upward chevron: the menu opens above the bar.
    let c = pos2(text_right + 4.0 + 3.5, menu_rect.center().y);
    ui.painter().add(egui::Shape::line(
        vec![c + vec2(-3.5, 1.5), c + vec2(0.0, -2.0), c + vec2(3.5, 1.5)],
        Stroke::new(1.4_f32, p.text_secondary),
    ));
    (toggle, Some(menu))
}

/// "0.78%", "12.5%", "400%": precision that suits the magnitude.
pub fn zoom_label(ratio: f64) -> String {
    let pct = ratio * 100.0;
    if pct >= 100.0 {
        format!("{pct:.0}%")
    } else if pct >= 10.0 {
        format!("{pct:.1}%")
    } else {
        format!("{pct:.2}%")
    }
}

/// Floating zoom bar: Fit, 1:1, −, readout, +. `ratio` is screen pixels per image pixel.
/// `labels` are the Fit caption and four tooltips. Compact mode keeps Fit and + only.
pub fn zoom_bar(
    ui: &Ui,
    p: Palette,
    rect: Rect,
    ratio: f64,
    actual_enabled: bool,
    compact: bool,
    labels: [&str; 5],
) -> Option<ZoomAction> {
    ui.interact(rect, ui.id().with("zoom-bar"), Sense::click_and_drag());
    card(ui.painter(), p, rect);
    let buttons = [
        (ZoomAction::Fit, labels[0], 46.0, labels[1]),
        (ZoomAction::Actual, "1:1", 40.0, labels[2]),
        (ZoomAction::Out, "−", 34.0, labels[3]),
        (ZoomAction::In, "+", 34.0, labels[4]),
    ];
    let actual = (ratio - 1.0).abs() < 0.001;
    let mut x = rect.left() + 4.0;
    let mut action = None;
    for (id, title, width, tip) in buttons {
        if compact && matches!(id, ZoomAction::Actual | ZoomAction::Out) {
            continue;
        }
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(width, CONTROL_H - 8.0));
        let enabled = id != ZoomAction::Actual || actual_enabled;
        let res = ui
            .interact(r, ui.id().with(("zoom", id as u8)), Sense::click_and_drag())
            .on_hover_text(tip);
        let active = id == ZoomAction::Actual && actual;
        if enabled && (res.hovered() || active) {
            ui.painter()
                .rect_filled(r, R_MD, if active { p.selected_bg } else { p.hover_bg });
        }
        let glyph = width < 36.0;
        optical_text(
            ui.painter(),
            r,
            None,
            title.to_owned(),
            FontId::proportional(if glyph { 16.0 } else { 13.0 }),
            if !enabled {
                p.text_muted
            } else if active {
                p.accent_text
            } else {
                p.text_secondary
            },
        );
        if enabled {
            if res.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if res.clicked() {
                action = Some(id);
            }
        }
        x += width;
        if id == ZoomAction::Out {
            let readout = Rect::from_min_size(pos2(x, r.top()), vec2(70.0, r.height()));
            optical_text(
                ui.painter(),
                readout,
                None,
                zoom_label(ratio),
                FontId::monospace(12.5),
                p.text_primary,
            );
            x += 70.0;
        }
    }
    action
}

/// Bare ruler with a soft halo; its right end sits at `right_bottom`.
pub fn scale_bar(
    painter: &egui::Painter,
    p: Palette,
    right_bottom: egui::Pos2,
    width: f32,
    label: String,
) {
    let (ink, halo) = if p.dark {
        (
            Color32::from_rgb(240, 244, 242),
            Color32::from_black_alpha(170),
        )
    } else {
        (p.text_primary, Color32::from_white_alpha(215))
    };
    let a = pos2(right_bottom.x - width, right_bottom.y);
    let b = right_bottom;
    let pts = vec![a - vec2(0.0, 5.0), a, b, b - vec2(0.0, 5.0)];
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(4.5_f32, halo)));
    painter.add(egui::Shape::line(pts, Stroke::new(1.6_f32, ink)));
    let galley = painter.layout_no_wrap(label, FontId::proportional(12.0), ink);
    let text_pos = pos2(b.x - galley.size().x, b.y - 8.0 - galley.size().y);
    painter.rect_filled(
        Rect::from_min_size(text_pos, galley.size()).expand2(vec2(4.0, 1.0)),
        4.0,
        halo,
    );
    painter.galley(text_pos, galley, ink);
}

/// Pick a 1-2-5 ruler length no longer than `max_points`. `units_per_point` is µm per point.
pub fn scale_bar_length(units_per_point: f64, max_points: f32) -> Option<(f32, String)> {
    let max_um = f64::from(max_points) * units_per_point;
    if !max_um.is_finite() || max_um <= 0.0 {
        return None;
    }
    let decade = 10f64.powf(max_um.log10().floor());
    let units = max_um / decade;
    let um = decade
        * if units >= 5.0 {
            5.0
        } else if units >= 2.0 {
            2.0
        } else {
            1.0
        };
    let label = if um >= 1000.0 {
        format!("{} mm", um / 1000.0)
    } else if um < 1.0 {
        format!("{:.0} nm", um * 1000.0)
    } else {
        format!("{um:.0} μm")
    };
    Some(((um / units_per_point) as f32, label))
}

/// Indeterminate progress line along the top edge of `rect`.
pub fn progress_line(painter: &egui::Painter, p: Palette, rect: Rect) {
    let t = painter.ctx().input(|i| i.time) as f32;
    let track = Rect::from_min_size(rect.min, vec2(rect.width(), 2.0));
    let w = rect.width() * 0.28;
    let x = rect.left() - w + (t * 0.8).fract() * (rect.width() + w);
    painter.rect_filled(
        Rect::from_min_size(pos2(x, track.top()), vec2(w, 2.0)).intersect(track),
        1.0,
        p.accent,
    );
    painter.ctx().request_repaint();
}

/// Transient error card anchored by its bottom center. Returns false once fully faded.
pub fn toast(
    ctx: &Context,
    p: Palette,
    bottom_center: egui::Pos2,
    max_width: f32,
    text: &str,
    age: f32,
) -> bool {
    toast_tinted(ctx, p, bottom_center, max_width, text, age, p.error_text)
}

/// Toast with a custom icon tint: accent for neutral notices, error for failures.
pub fn toast_tinted(
    ctx: &Context,
    p: Palette,
    bottom_center: egui::Pos2,
    max_width: f32,
    text: &str,
    age: f32,
    tint: Color32,
) -> bool {
    if age > 4.2 {
        return false;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    let alpha = (1.0 - (age - 3.7).max(0.0) / 0.5).clamp(0.0, 1.0) * (age / 0.15).min(1.0);
    egui::Area::new(egui::Id::new("viewer-toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(bottom_center + vec2(0.0, 6.0 * (1.0 - alpha)))
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            surface(p)
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.set_max_width(max_width);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        paint_icon(ui.painter(), r.center(), Icon::Info, tint);
                        ui.add(
                            egui::Label::new(RichText::new(text).size(13.0).color(p.text_primary))
                                .wrap(),
                        );
                    });
                });
        });
    true
}

/// Rounded rectangle painted with a texture (thumbnails, previews).
pub fn rounded_image(painter: &egui::Painter, texture: egui::TextureId, rect: Rect, radius: u8) {
    painter.add(
        egui::epaint::RectShape::filled(rect, CornerRadius::same(radius), Color32::WHITE)
            .with_texture(
                texture,
                Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)),
            ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_preferences_switch_theme_and_language_independently() {
        let ctx = Context::default();
        let mut mode = ThemeMode::Night;
        let mut language = Language::Chinese;
        let mut buttons = Vec::new();
        let mut render = |events, buttons: &mut Vec<Rect>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 500.0))),
                events,
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                let palette = mode.palette();
                egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label("File");
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let (_, rects) =
                                toolbar_preferences(ui, &mut language, &mut mode, palette);
                            *buttons = rects.to_vec();
                        });
                    });
                });
            });
            (output, language, mode)
        };
        render(vec![], &mut buttons);
        let [theme, globe] = buttons[..] else {
            panic!("expected two icon buttons")
        };
        let click = |pos| {
            [true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            })
        };
        let (_, lang, mode_after) = render(click(theme.center()).into(), &mut buttons);
        assert_eq!((lang, mode_after), (Language::Chinese, ThemeMode::Day));
        render(click(globe.center()).into(), &mut buttons);
        let (menu, _, _) = render(vec![], &mut buttons);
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
        let (_, lang, mode_after) = render(click(english).into(), &mut buttons);
        assert_eq!((lang, mode_after), (Language::English, ThemeMode::Day));
    }

    #[test]
    fn ruler_picks_one_two_five_steps() {
        assert_eq!(scale_bar_length(0.25, 80.0), Some((80.0, "20 μm".into())));
        assert_eq!(scale_bar_length(20.0, 108.0), Some((100.0, "2 mm".into())));
        assert_eq!(scale_bar_length(f64::NAN, 100.0), None);
    }

    #[test]
    fn neutral_roles_share_one_gray_ramp() {
        // Chrome shares the canvas' neutral ramp so no two grays fight each other.
        for p in [DAY_PALETTE, NIGHT_PALETTE] {
            for c in [
                p.canvas_bg,
                p.surface_bar,
                p.surface_panel,
                p.surface_control,
                p.surface_popup,
                p.border_subtle,
                p.border_control,
                p.text_primary,
                p.text_secondary,
                p.text_muted,
                p.hover_bg,
                p.active_bg,
            ] {
                assert!(c.r() == c.g() && c.g() == c.b(), "{c:?}");
            }
            // The canvas sits below the panels in both themes.
            let lum = |c: Color32| u32::from(c.r());
            assert!(lum(p.canvas_bg) < lum(p.surface_panel));
        }
    }

    #[test]
    fn segmented_labels_share_one_baseline_across_descenders_and_cjk() {
        let ctx = Context::default();
        install_fonts(&ctx);
        apply_theme(&ctx, ThemeMode::Night);
        let p = NIGHT_PALETTE;
        for items in [
            [
                ("Original", None),
                ("MPR", None),
                ("Compare", None),
                ("3D", None),
            ],
            [
                ("原片", None),
                ("三平面", None),
                ("对照", None),
                ("三维", None),
            ],
        ] {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 80.0))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        segmented(ui, p, &items, 3);
                    });
                },
            );
            let ys: Vec<(String, f32, f32)> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some((
                        t.galley.text().to_owned(),
                        t.pos.y,
                        t.pos.y + t.galley.mesh_bounds.min.y,
                    )),
                    _ => None,
                })
                .collect();
            assert_eq!(ys.len(), 4);
            // Every segment in the pill must share the exact same galley y (baseline), so labels
            // without descenders ("MPR", "3D") never drop below "Original" and "Compare".
            assert!(
                ys.windows(2).all(|w| (w[0].1 - w[1].1).abs() < 1e-4),
                "mismatched baselines: {ys:?}"
            );
        }
    }
}
