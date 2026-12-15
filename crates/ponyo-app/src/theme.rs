//! 设计令牌与全局样式（见 reviews/ponyo/redesign/design-spec.md）。
use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle, Vec2};

pub const BG: Color32 = Color32::from_rgb(0x14, 0x14, 0x14);
pub const SURFACE: Color32 = Color32::from_rgb(0x1D, 0x1D, 0x1F);
pub const SURFACE_2: Color32 = Color32::from_rgb(0x26, 0x26, 0x28);
pub const TEXT: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF4);
pub const MUTED: Color32 = Color32::from_rgb(0xA8, 0xA2, 0x9E);
pub const ACCENT: Color32 = Color32::from_rgb(0xD8, 0x5A, 0x30);
pub const BORDER: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
pub const RADIUS_CARD: u8 = 10;
pub const RADIUS_WIDGET: u8 = 8;
pub const MOTION_FAST: f32 = 0.12;
pub const CARD_RATIO: f32 = 9.0 / 16.0;

/// 明暗两套语义色。深色主题沿用暗色令牌，浅色主题提供同语义的浅底深字版本，
/// 避免浅色下深底浅字（如深灰按钮配深字）导致对比度不足（design-spec 要求正文 ≥4.5:1）。
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_2: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub border: Color32,
}

pub const DARK: Palette = Palette { bg: BG, surface: SURFACE, surface_2: SURFACE_2, text: TEXT, muted: MUTED, accent: ACCENT, border: BORDER };

/// 浅色令牌：白底 + 近黑正文（对比度≈15:1），次文字压深到 #57534E（对白底≈6.6:1）。
pub const LIGHT: Palette = Palette {
    bg: Color32::from_rgb(0xFA, 0xFA, 0xF9),
    surface: Color32::WHITE,
    surface_2: Color32::from_rgb(0xF2, 0xF1, 0xEF),
    text: Color32::from_rgb(0x1C, 0x19, 0x17),
    muted: Color32::from_rgb(0x57, 0x53, 0x4E),
    accent: Color32::from_rgb(0xC2, 0x41, 0x0C),
    border: Color32::from_rgb(0xE7, 0xE5, 0xE4),
};

/// 当前上下文的主题调色板；浅色主题返回 [`LIGHT`]，其余返回 [`DARK`]。
pub fn palette(ctx: &egui::Context) -> Palette {
    if ctx.theme() == egui::Theme::Light { LIGHT } else { DARK }
}

pub fn surface(ctx: &egui::Context) -> Color32 { palette(ctx).surface }
pub fn surface_2(ctx: &egui::Context) -> Color32 { palette(ctx).surface_2 }
pub fn text(ctx: &egui::Context) -> Color32 { palette(ctx).text }
pub fn muted(ctx: &egui::Context) -> Color32 { palette(ctx).muted }
pub fn border(ctx: &egui::Context) -> Color32 { palette(ctx).border }

/// 浅色控件的一组完整视觉，避免沿用深色 base 造成「深底深字」。
fn light_widgets(p: Palette) -> egui::style::Widgets {
    use egui::style::WidgetVisuals;
    let base = |bg: Color32, fg: Color32, stroke: Color32| WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: Stroke::new(1.0, stroke),
        fg_stroke: Stroke::new(1.0, fg),
        corner_radius: CornerRadius::same(RADIUS_WIDGET),
        expansion: 0.0,
    };
    egui::style::Widgets {
        noninteractive: base(p.surface, p.muted, p.border),
        inactive: base(p.surface_2, p.text, p.border),
        hovered: base(Color32::from_rgb(0xE9, 0xE6, 0xE3), p.text, p.accent),
        active: base(p.accent, Color32::WHITE, p.accent),
        open: base(p.surface_2, p.text, p.accent.gamma_multiply(0.7)),
    }
}

/// 深色控件的一组完整视觉。
fn dark_widgets(p: Palette) -> egui::style::Widgets {
    use egui::style::WidgetVisuals;
    let base = |bg: Color32, fg: Color32, stroke: Color32| WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: bg,
        bg_stroke: Stroke::new(1.0, stroke),
        fg_stroke: Stroke::new(1.0, fg),
        corner_radius: CornerRadius::same(RADIUS_WIDGET),
        expansion: 0.0,
    };
    egui::style::Widgets {
        noninteractive: base(p.surface, p.muted, p.border),
        inactive: base(p.surface_2, p.text, p.border),
        hovered: base(Color32::from_rgb(0x30, 0x30, 0x33), p.text, p.accent.gamma_multiply(0.7)),
        active: base(p.accent, Color32::WHITE, p.accent),
        open: base(p.surface_2, p.text, p.accent.gamma_multiply(0.6)),
    }
}

fn build_style(mut style: egui::Style, p: Palette, dark: bool) -> egui::Style {
    style.animation_time = MOTION_FAST;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(32.0, 30.0);
    style.spacing.window_margin = egui::Margin::same(14);
    style.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
    style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
    let v = &mut style.visuals;
    v.dark_mode = dark;
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.extreme_bg_color = p.surface_2;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.widgets = if dark { dark_widgets(p) } else { light_widgets(p) };
    style
}

pub fn apply(ctx: &egui::Context, theme: i32) {
    ctx.set_theme(match theme { 1 => egui::ThemePreference::Light, 2 => egui::ThemePreference::Dark, _ => egui::ThemePreference::System });
    let dark = build_style((*ctx.style_of(egui::Theme::Dark)).clone(), DARK, true);
    let light = build_style((*ctx.style_of(egui::Theme::Light)).clone(), LIGHT, false);
    ctx.set_style_of(egui::Theme::Dark, dark);
    ctx.set_style_of(egui::Theme::Light, light);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG 相对亮度。
    fn luminance(c: Color32) -> f32 {
        let ch = |v: u8| { let s = v as f32 / 255.0; if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) } };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (l1, l2) = (luminance(a), luminance(b));
        let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    /// 正文对表面、次文字对表面都必须 ≥4.5:1（design-spec 可访问性要求）。
    #[test]
    fn both_themes_meet_text_contrast() {
        for (name, p) in [("dark", DARK), ("light", LIGHT)] {
            for (label, fg) in [("text", p.text), ("muted", p.muted)] {
                let on_surface = contrast(fg, p.surface);
                let on_bg = contrast(fg, p.bg);
                assert!(on_surface >= 4.5, "{name}/{label} on surface = {on_surface:.2} < 4.5");
                assert!(on_bg >= 4.5, "{name}/{label} on bg = {on_bg:.2} < 4.5");
            }
        }
    }

    /// 浅色主题的 inactive 按钮必须浅底深字（不能沿用深色底）。
    #[test]
    fn light_inactive_button_is_dark_text_on_light_fill() {
        let w = light_widgets(LIGHT).inactive;
        assert!(luminance(w.fg_stroke.color) < luminance(w.bg_fill), "浅色按钮应为深字浅底");
        assert!(contrast(w.fg_stroke.color, w.bg_fill) >= 4.5);
    }
}
