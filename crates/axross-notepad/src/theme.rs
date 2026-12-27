//! The Hallmark "Console" look of the axross Rust apps (same tokens as axross-wifi-manager)
//! plus the syntax colours of the editor. Original header: the Hallmark "Console" look of the axross Rust apps (the axross design spec:
//! graphite dark, the default, and paper light; tokens in
//! OKLCH there, sRGB here). Amber means *you*: your networks, your actions,
//! the primary control, the selection. Cool blue means *the instrument*:
//! what the hardware and the kernel report. No shadows, no gradients.
//!
//! Fonts: egui's bundled ones (as the other axross Rust apps): proportional for what a
//! person reads, monospace for what the radio reports.

use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, Style, TextStyle, Vec2, Visuals};

/// The colour tokens of one mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub paper: Color32,
    pub paper2: Color32,
    pub paper3: Color32,
    pub ink: Color32,
    pub ink2: Color32,
    pub muted: Color32,
    pub rule: Color32,
    pub rule2: Color32,
    pub accent: Color32,
    pub accent_ink: Color32,
    pub accent_soft: Color32,
    pub cool: Color32,
    pub cool_soft: Color32,
    pub ok: Color32,
    pub ok_soft: Color32,
    pub bad: Color32,
    pub bad_soft: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Graphite (dark, the default).
pub const DARK: Palette = Palette {
    paper: hex(0x0d1013),
    paper2: hex(0x15191c),
    paper3: hex(0x06080b),
    ink: hex(0xeceff2),
    ink2: hex(0xc3c8cc),
    muted: hex(0x9da2a8),
    rule: hex(0x2d3135),
    rule2: hex(0x484e54),
    accent: hex(0xf7b83d),
    accent_ink: hex(0x1c0e00),
    accent_soft: hex(0x38280a),
    cool: hex(0x6ebcfc),
    cool_soft: hex(0x142e43),
    ok: hex(0x61cb7c),
    ok_soft: hex(0x162519),
    bad: hex(0xf66d67),
    bad_soft: hex(0x2f1a18),
};

/// Paper (light).
pub const LIGHT: Palette = Palette {
    paper: hex(0xf7f5f1),
    paper2: hex(0xfdfcf9),
    paper3: hex(0xece9e4),
    ink: hex(0x17130f),
    ink2: hex(0x37322e),
    muted: hex(0x5a544f),
    rule: hex(0xd8d3cf),
    rule2: hex(0xb0a9a5),
    accent: hex(0xa15c00),
    accent_ink: hex(0xfcfaf6),
    accent_soft: hex(0xf6e2c0),
    cool: hex(0x0465af),
    cool_soft: hex(0xd8ebfb),
    ok: hex(0x137738),
    ok_soft: hex(0xdef1e1),
    bad: hex(0xb63132),
    bad_soft: hex(0xffe4e1),
};

/// The colours of highlighted code, per mode.
#[derive(Clone, Copy, Debug)]
pub struct Syntax {
    pub keyword: Color32,
    pub function: Color32,
    pub type_: Color32,
    pub string: Color32,
    pub number: Color32,
    pub comment: Color32,
    pub constant: Color32,
    pub operator: Color32,
    pub property: Color32,
    pub punctuation: Color32,
    pub tag: Color32,
    pub attribute: Color32,
    pub escape: Color32,
    pub title: Color32,
    pub link: Color32,
    /// The gutter's line numbers, the current line's, and whitespace marks.
    pub gutter: Color32,
    pub gutter_active: Color32,
    pub whitespace: Color32,
    pub current_line: Color32,
    pub match_bg: Color32,
    pub match_active_bg: Color32,
    pub selection: Color32,
    /// "Mark all" highlights, bookmarks and the changed characters of a diff.
    pub mark_bg: Color32,
    pub bookmark: Color32,
    pub diff_add_strong: Color32,
    pub diff_del_strong: Color32,
    pub fold_chip: Color32,
}

pub const SYN_DARK: Syntax = Syntax {
    keyword: hex(0xf2b04a),
    function: hex(0x6ebcfc),
    type_: hex(0x4fd6be),
    string: hex(0x8fd49a),
    number: hex(0xd3a4ff),
    comment: hex(0xa3acb2),
    constant: hex(0xff9f7f),
    operator: hex(0xc3c8cc),
    property: hex(0xa9c9e8),
    punctuation: hex(0xb0b5ba),
    tag: hex(0xff8480),
    attribute: hex(0xe3c274),
    escape: hex(0xffd479),
    title: hex(0xf7b83d),
    link: hex(0x6ebcfc),
    gutter: hex(0x6d757c),
    gutter_active: hex(0xc3c8cc),
    whitespace: hex(0x3a4046),
    current_line: hex(0x13181c),
    match_bg: hex(0x2c3b18),
    match_active_bg: hex(0x5a4310),
    selection: hex(0x2b3f57),
    mark_bg: hex(0x432d5c),
    bookmark: hex(0x6ebcfc),
    diff_add_strong: hex(0x1f5a30),
    diff_del_strong: hex(0x74302b),
    fold_chip: hex(0x20262b),
};

pub const SYN_LIGHT: Syntax = Syntax {
    keyword: hex(0x8a4d00),
    function: hex(0x0465af),
    type_: hex(0x006a5e),
    string: hex(0x1a6e31),
    number: hex(0x7a3db3),
    comment: hex(0x5f5953),
    constant: hex(0x9e3d24),
    operator: hex(0x37322e),
    property: hex(0x3c5f85),
    punctuation: hex(0x5a544f),
    tag: hex(0xb63132),
    attribute: hex(0x84560a),
    escape: hex(0x8a5a00),
    title: hex(0x8f5200),
    link: hex(0x0465af),
    gutter: hex(0x8b847d),
    gutter_active: hex(0x37322e),
    whitespace: hex(0xd4cec8),
    current_line: hex(0xf0ede7),
    match_bg: hex(0xd9eec3),
    match_active_bg: hex(0xf6d98f),
    selection: hex(0xcfe3f7),
    mark_bg: hex(0xdcc7f2),
    bookmark: hex(0x0465af),
    diff_add_strong: hex(0xa6dfb3),
    diff_del_strong: hex(0xf4b4ad),
    fold_chip: hex(0xe8e4de),
};

pub fn syntax(dark: bool) -> &'static Syntax {
    if dark { &SYN_DARK } else { &SYN_LIGHT }
}

impl Syntax {
    pub fn color(&self, c: axross_notepad_core::lang::Class, ink: Color32) -> Color32 {
        use axross_notepad_core::lang::Class::*;
        match c {
            Plain | Variable => ink,
            Keyword => self.keyword,
            Function => self.function,
            Type => self.type_,
            String => self.string,
            Number => self.number,
            Comment => self.comment,
            Constant => self.constant,
            Operator => self.operator,
            Property => self.property,
            Punctuation => self.punctuation,
            Tag => self.tag,
            Attribute => self.attribute,
            Escape => self.escape,
            Title | Strong => self.title,
            Emphasis => self.string,
            Link => self.link,
        }
    }
}

/// The ground of the text: the page itself in dark, the lightest paper in light.
pub fn editor_bg(dark: bool) -> Color32 {
    if dark { DARK.paper } else { LIGHT.paper2 }
}

pub const RADIUS_PANEL: u8 = 10;
pub const RADIUS_CONTROL: u8 = 6;
#[allow(dead_code)]
pub const RADIUS_CHIP: u8 = 4;
pub const CONTROL_H: f32 = 36.0;

/// The palette of the style in use.
#[allow(dead_code)]
pub fn of(ui: &egui::Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn section() -> TextStyle {
    TextStyle::Name("section".into())
}

#[allow(dead_code)]
pub fn mono() -> FontId {
    FontId::new(13.0, FontFamily::Monospace)
}

fn widget(bg: Color32, stroke: Stroke, fg: Color32, v: &mut egui::style::WidgetVisuals) {
    v.bg_fill = bg;
    v.weak_bg_fill = bg;
    v.bg_stroke = stroke;
    v.fg_stroke = Stroke::new(1.0, fg);
    v.corner_radius = CornerRadius::same(RADIUS_CONTROL);
    v.expansion = 0.0;
}

pub fn visuals(p: &Palette, dark: bool) -> Visuals {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.override_text_color = None;
    v.panel_fill = p.paper;
    v.window_fill = p.paper2;
    v.faint_bg_color = p.paper2;
    v.extreme_bg_color = p.paper3;
    v.text_edit_bg_color = Some(p.paper3);
    v.code_bg_color = p.paper3;
    v.window_stroke = Stroke::new(1.0, p.rule);
    v.window_corner_radius = CornerRadius::same(RADIUS_PANEL);
    v.menu_corner_radius = CornerRadius::same(RADIUS_CONTROL);
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.hyperlink_color = p.ink;
    v.warn_fg_color = p.accent;
    v.error_fg_color = p.bad;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    v.striped = false;
    widget(p.paper2, Stroke::new(1.0, p.rule), p.ink, &mut v.widgets.noninteractive);
    widget(p.paper2, Stroke::new(1.0, p.rule2), p.ink, &mut v.widgets.inactive);
    widget(p.paper, Stroke::new(1.0, p.rule2), p.ink, &mut v.widgets.hovered);
    // keyboard focus draws with the "active" visuals: a 2 px amber ring
    widget(p.paper3, Stroke::new(2.0, p.accent), p.ink, &mut v.widgets.active);
    widget(p.paper3, Stroke::new(1.0, p.rule2), p.ink, &mut v.widgets.open);
    v
}

pub fn style(dark: bool) -> Style {
    let p = if dark { &DARK } else { &LIGHT };
    let mut s = Style { visuals: visuals(p, dark), ..Style::default() };
    use FontFamily::{Monospace, Proportional};
    s.text_styles = [
        (TextStyle::Small, FontId::new(12.0, Proportional)),
        (TextStyle::Body, FontId::new(14.0, Proportional)),
        (TextStyle::Button, FontId::new(14.0, Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, Monospace)),
        (TextStyle::Heading, FontId::new(19.2, Proportional)),
        (section(), FontId::new(16.0, Proportional)),
    ]
    .into();
    s.spacing.item_spacing = Vec2::new(8.0, 8.0);
    s.spacing.button_padding = Vec2::new(14.0, 6.0);
    s.spacing.interact_size.y = CONTROL_H;
    s.spacing.window_margin = Margin::symmetric(24, 16);
    s.spacing.menu_margin = Margin::same(8);
    s.spacing.indent = 16.0;
    s.animation_time = 0.18;
    s
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    ctx.set_style_of(egui::Theme::Dark, style(true));
    ctx.set_style_of(egui::Theme::Light, style(false));
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    // (the text size is the app's own: Ctrl+plus/minus/0 and Ctrl+wheel change that, not the whole UI's scale)
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

/// A small label chip.
#[allow(dead_code)]
pub fn chip(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(RADIUS_CHIP))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| ui.label(egui::RichText::new(text).color(fg).small()))
        .response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color32) -> f64 {
        let f = |v: u8| {
            let s = v as f64 / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_contrast_meets_wcag_aa() {
        for p in [&DARK, &LIGHT] {
            for bg in [p.paper, p.paper2] {
                assert!(contrast(p.ink, bg) >= 4.5);
                assert!(contrast(p.muted, bg) >= 4.5);
                assert!(contrast(p.cool, bg) >= 4.5);
                assert!(contrast(p.bad, bg) >= 4.5);
            }
            assert!(contrast(p.accent_ink, p.accent) >= 4.5);
            assert!(contrast(p.ink2, p.accent_soft) >= 4.5);
            assert!(contrast(p.ink2, p.cool_soft) >= 4.5);
        }
    }

    #[test]
    fn code_colours_are_readable() {
        for (p, s) in [(&DARK, &SYN_DARK), (&LIGHT, &SYN_LIGHT)] {
            for (name, c) in [
                ("keyword", s.keyword),
                ("function", s.function),
                ("type", s.type_),
                ("string", s.string),
                ("number", s.number),
                ("comment", s.comment),
                ("constant", s.constant),
                ("operator", s.operator),
                ("property", s.property),
                ("punctuation", s.punctuation),
                ("tag", s.tag),
                ("attribute", s.attribute),
                ("escape", s.escape),
                ("title", s.title),
                ("link", s.link),
            ] {
                assert!(
                    contrast(c, editor_bg(p.paper == DARK.paper)) >= 4.5,
                    "{name} on the editor ground: {:.2}",
                    contrast(c, editor_bg(p.paper == DARK.paper))
                );
            }
            assert!(contrast(s.gutter, p.paper2) >= 3.0);
            assert!(contrast(p.ink, s.selection) >= 7.0);
            // every code colour stays readable on a selection (WCAG AA, 4.5:1)
            for (name, c) in [
                ("keyword", s.keyword),
                ("function", s.function),
                ("type", s.type_),
                ("string", s.string),
                ("number", s.number),
                ("comment", s.comment),
                ("constant", s.constant),
                ("operator", s.operator),
                ("property", s.property),
                ("punctuation", s.punctuation),
                ("tag", s.tag),
                ("attribute", s.attribute),
                ("escape", s.escape),
                ("title", s.title),
                ("link", s.link),
            ] {
                assert!(contrast(c, s.selection) >= 4.5, "{name} on the selection: {:.2}", contrast(c, s.selection));
            }
            assert!(contrast(p.ink, s.match_active_bg) >= 7.0);
            for (name, bg) in [
                ("mark", s.mark_bg),
                ("diff add", s.diff_add_strong),
                ("diff delete", s.diff_del_strong),
                ("fold chip", s.fold_chip),
            ] {
                assert!(contrast(p.ink, bg) >= 7.0, "{name}: {:.2}", contrast(p.ink, bg));
            }
            assert!(contrast(s.bookmark, p.paper2) >= 3.0);
        }
    }
}
