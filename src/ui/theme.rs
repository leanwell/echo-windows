use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Background, BoxShadow, Context, Div, Hsla,
    InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement, Pixels, Render,
    RenderImage, Rgba, SharedString, Size, Stateful, StatefulInteractiveElement, Styled,
    StyledImage as _, Window, div, hsla, img, linear_color_stop, linear_gradient, point, px, rgba,
};

use crate::models::{AmbientPalette, ShaderSettings};
use crate::ui::motion;

pub const FONT_FAMILY: &str = "Inter";
pub const UI_SCALE_PRESETS: &[f32] = &[0.65, 0.78, 0.90, 1.00, 1.15];

pub fn sf(base: f32, scale: f32) -> f32 {
    (base * scale).max(1.0)
}

pub fn s(base: f32, scale: f32) -> Pixels {
    px((base * scale).round().max(1.0))
}

pub fn so(base: f32, scale: f32) -> Pixels {
    px((base * scale).round())
}

pub fn top_nav_height_px(vp_h: f32, scale: f32) -> f32 {
    let base = if vp_h < 620.0 { 56.0 } else { 67.0 };
    (base * scale).round().max(1.0)
}

pub fn playback_bar_height_px(vp_h: f32, scale: f32) -> f32 {
    let base = if vp_h < 620.0 { 82.0 } else { 100.0 };
    (base * scale).round().max(1.0)
}

pub struct TooltipPill {
    label: SharedString,
    scale: f32,
}

impl TooltipPill {
    pub fn build(label: impl Into<SharedString>, scale: f32, cx: &mut App) -> AnyView {
        let label = label.into();
        cx.new(|_| Self { label, scale }).into()
    }
}

impl Render for TooltipPill {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(s(10.0, self.scale))
            .py(s(5.0, self.scale))
            .rounded(s(8.0, self.scale))
            .bg(rgba(0x100D1EF2))
            .border_1()
            .border_color(glass_border())
            .text_size(s(12.0, self.scale))
            .text_color(text_primary())
            .child(self.label.clone())
    }
}

pub fn glass_surface() -> Rgba {
    rgba(0x939CFF14)
}

pub fn glass_surface_hover() -> Rgba {
    rgba(0x939CFF29)
}

pub fn glass_border() -> Rgba {
    rgba(0xFFFFFF24)
}

pub fn glass_rim_border() -> Rgba {
    rgba(0xFFFFFF22)
}

pub fn glass_sheen() -> Background {
    linear_gradient(
        135.0,
        linear_color_stop(rgba(0xFFFFFF18), 0.0),
        linear_color_stop(rgba(0xFFFFFF04), 1.0),
    )
}

pub fn glass_shadow(scale: f32) -> BoxShadow {
    BoxShadow {
        color: rgba(0x05030C7A).into(),
        offset: point(px(0.0), s(8.0, scale)),
        blur_radius: s(24.0, scale),
        spread_radius: px(0.0),
    }
}

pub fn subtle_nav_shadow(scale: f32) -> BoxShadow {
    BoxShadow {
        color: rgba(0x05030C22).into(),
        offset: point(px(0.0), s(2.0, scale)),
        blur_radius: s(8.0, scale),
        spread_radius: px(0.0),
    }
}

pub fn card_hover_black() -> Background {
    linear_gradient(
        0.0,
        linear_color_stop(rgba(0x000000EC), 0.0),
        linear_color_stop(rgba(0x00000000), 1.0),
    )
}

/// Attaches a spring-driven smooth hover + tactile click/press highlight to a Stateful<Div>.
/// Call before adding foreground children so the animated highlight layer paints behind them.
pub fn with_smooth_hover(
    el: Stateful<Div>,
    id: impl AsRef<str>,
    hover_bg: Rgba,
    radius: Pixels,
) -> Stateful<Div> {
    let id_str = id.as_ref().to_string();
    let hover_t = motion::hover_progress(&id_str);
    let press_t = motion::press_progress(&id_str);
    let sleek = motion::current_settings().sleek_curves;

    let id_hov = id_str.clone();
    let id_down = id_str.clone();
    let id_up = id_str.clone();
    let id_up_out = id_str;

    let fill_color = if sleek && press_t > 0.005 {
        let base_hov = motion::scale_alpha(hover_bg, hover_t);
        motion::lerp_rgba(base_hov, rgba(0xFFFFFF2A), press_t * 0.45)
    } else {
        motion::scale_alpha(hover_bg, hover_t)
    };

    el.relative()
        .on_hover(move |hovered, window, _| {
            motion::set_hovered(&id_hov, *hovered, window);
            if !*hovered {
                motion::set_pressed(&id_hov, false, window);
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_down, true, window);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up, false, window);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up_out, false, window);
        })
        .when(hover_t > 0.002 || (sleek && press_t > 0.002), |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .bg(fill_color),
            )
        })
}

/// Smoothly interpolates an element's own background between `base_bg` and `hover_bg`
/// with tactile press feedback. Safe to call before or after adding children.
pub fn apply_smooth_hover(
    el: Stateful<Div>,
    id: impl AsRef<str>,
    base_bg: Rgba,
    hover_bg: Rgba,
) -> Stateful<Div> {
    let id_str = id.as_ref().to_string();
    let hover_t = motion::hover_progress(&id_str);
    let press_t = motion::press_progress(&id_str);
    let sleek = motion::current_settings().sleek_curves;

    let id_hov = id_str.clone();
    let id_down = id_str.clone();
    let id_up = id_str.clone();
    let id_up_out = id_str;

    let mut bg = motion::lerp_rgba(base_bg, hover_bg, hover_t);
    if sleek && press_t > 0.005 {
        bg = motion::lerp_rgba(bg, rgba(0xFFFFFF30), press_t * 0.35);
    }

    el.bg(bg)
        .on_hover(move |hovered, window, _| {
            motion::set_hovered(&id_hov, *hovered, window);
            if !*hovered {
                motion::set_pressed(&id_hov, false, window);
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_down, true, window);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up, false, window);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up_out, false, window);
        })
}

/// Smoothly transitions an element's background between `inactive_bg` and `active_bg`
/// using a CSS-like short delay + smooth ease-in-out, layered with smooth hover and press.
pub fn apply_smooth_button_bg(
    el: Stateful<Div>,
    id: impl AsRef<str>,
    active: bool,
    inactive_bg: Rgba,
    active_bg: Rgba,
    hover_bg: Rgba,
) -> Stateful<Div> {
    let id_str = id.as_ref().to_string();
    let active_t = motion::transition_delayed(&format!("{id_str}-active"), active, 45.0, 220.0);
    let hover_t = motion::hover_progress(&id_str);
    let press_t = motion::press_progress(&id_str);
    let sleek = motion::current_settings().sleek_curves;

    let id_hov = id_str.clone();
    let id_down = id_str.clone();
    let id_up = id_str.clone();
    let id_up_out = id_str;

    let inactive_with_hover = motion::lerp_rgba(inactive_bg, hover_bg, hover_t);
    let active_with_hover = motion::lerp_rgba(active_bg, rgba(0xFFFFFF26), hover_t * 0.25);
    let mut bg = motion::lerp_rgba(inactive_with_hover, active_with_hover, active_t);
    if sleek && press_t > 0.005 {
        bg = motion::lerp_rgba(bg, rgba(0xFFFFFF30), press_t * 0.35);
    }

    el.bg(bg)
        .on_hover(move |hovered, window, _| {
            motion::set_hovered(&id_hov, *hovered, window);
            if !*hovered {
                motion::set_pressed(&id_hov, false, window);
            }
        })
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_down, true, window);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up, false, window);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, _| {
            motion::set_pressed(&id_up_out, false, window);
        })
}

pub fn transparent() -> Rgba {
    rgba(0x00000000)
}

pub fn frosted_glass_layers(
    frosted: Option<Arc<RenderImage>>,
    viewport: Size<Pixels>,
    align_bottom: bool,
    frosted_opacity: f32,
) -> AnyElement {
    let op = frosted_opacity.clamp(0.0, 1.0);
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .when(op > 0.005, |container| {
            container.when_some(frosted, |el, render_img| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(op)
                        .child(
                            img(render_img)
                                .w(viewport.width)
                                .h(viewport.height)
                                .object_fit(ObjectFit::Cover)
                                .absolute()
                                .left_0()
                                .when(align_bottom, |i| i.bottom_0())
                                .when(!align_bottom, |i| i.top_0()),
                        ),
                )
            })
        })
        .child(div().absolute().inset_0().bg(rgba(0xFFFFFF0C)))
        .child(div().absolute().inset_0().bg(glass_sheen()))
        .into_any_element()
}

pub fn floating_glass_layers(
    palette: AmbientPalette,
    angle_deg: f32,
    corner_radius: Pixels,
) -> AnyElement {
    let p = palette.primary_hsl;
    let sec = palette.secondary_hsl;
    let primary_c = hsla(p[0], p[1], (p[2] + 0.08).clamp(0.20, 0.34), 0.82);
    let secondary_c = hsla(sec[0], sec[1], (sec[2] + 0.08).clamp(0.18, 0.32), 0.82);

    div()
        .absolute()
        .inset_0()
        .rounded(corner_radius)
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner_radius)
                .bg(linear_gradient(
                    angle_deg,
                    linear_color_stop(primary_c, 0.0),
                    linear_color_stop(secondary_c, 1.0),
                )),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner_radius)
                .bg(rgba(0xFFFFFF10)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner_radius)
                .bg(glass_sheen()),
        )
        .into_any_element()
}

pub fn active_pill() -> Rgba {
    rgba(0x939CFF38)
}

pub const DEFAULT_SEEKBAR_COLOR: u32 = 0x7B5CFAFF;

pub fn accent_seeker() -> Rgba {
    rgba(DEFAULT_SEEKBAR_COLOR)
}

pub fn seekbar_color(shader: ShaderSettings, palette: AmbientPalette) -> Rgba {
    if shader.enabled && shader.seekbar_match_album_art {
        let p = palette.primary_hsl;
        let h = p[0];
        let sat = (p[1] * 1.15).clamp(0.45, 0.90);
        let l = 0.62;
        Rgba::from(hsla(h, sat, l, 1.0))
    } else {
        rgba(shader.seekbar_custom_color)
    }
}

pub fn rgba_to_u32(c: Rgba) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    let a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 24) | (g << 16) | (b << 8) | a
}

pub fn scroll_track() -> Rgba {
    rgba(0x939CFF14)
}

pub fn scroll_thumb() -> Rgba {
    rgba(0x939CFF6B)
}

pub fn text_primary() -> Rgba {
    rgba(0xFFFFFFFF)
}

pub fn text_secondary() -> Rgba {
    rgba(0xD4D6F5FF)
}

pub fn text_muted() -> Rgba {
    rgba(0xC2C2C2FF)
}

pub fn dashboard_tint() -> Rgba {
    rgba(0x16112438)
}

pub fn error_surface() -> Rgba {
    rgba(0x6E1B28E6)
}

pub fn error_border() -> Rgba {
    rgba(0xFF7A8AFF)
}

pub fn focus_ring() -> Rgba {
    rgba(0xC4C9FFFF)
}

pub fn icon_disabled() -> Rgba {
    rgba(0xFFFFFF40)
}

pub fn popover_bg() -> Rgba {
    rgba(0x141022F5)
}

pub fn palette_hsla(palette: AmbientPalette) -> (Hsla, Hsla) {
    let p = palette.primary_hsl;
    let s = palette.secondary_hsl;
    (hsla(p[0], p[1], p[2], 1.0), hsla(s[0], s[1], s[2], 1.0))
}

/// Picks a high-contrast timestamp foreground color once per track from cached cover luminance.
/// Darkens on bright/white shader backdrops and stays light on dark or shader-free backgrounds.
pub fn adaptive_timestamp_color(cover_luminance: f32, shader_bg_active: bool) -> Rgba {
    if shader_bg_active && cover_luminance >= 0.45 {
        rgba(0x12101AE0)
    } else {
        rgba(0xE8EAF6DC)
    }
}

pub fn format_time_display(pos_ms: u64, dur_ms: u64, show_remaining: bool) -> String {
    if show_remaining {
        format!("-{}", crate::models::format_millis(dur_ms.saturating_sub(pos_ms)))
    } else {
        crate::models::format_millis(pos_ms)
    }
}

pub fn format_playback_bar_timestamp(pos_ms: u64, dur_ms: u64, show_remaining: bool) -> String {
    if show_remaining {
        format_time_display(pos_ms, dur_ms, true)
    } else {
        format!(
            "{} / {}",
            format_time_display(pos_ms, dur_ms, false),
            crate::models::format_millis(dur_ms)
        )
    }
}

/// Renders timestamp text with fixed per-character horizontal slots so changing digits
/// (e.g. `2` vs `3` vs `1`) never shift surrounding layout or jitter horizontally.
pub fn render_locked_time_text(text: &str, font_size: f32, scale: f32, color: Rgba) -> Div {
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .text_size(s(font_size, scale))
        .text_color(color);

    for ch in text.chars() {
        let cell = match ch {
            '0'..='9' => div()
                .w(s(font_size * 0.62, scale))
                .flex()
                .justify_center()
                .child(ch.to_string()),
            ':' => div()
                .w(s(font_size * 0.34, scale))
                .flex()
                .justify_center()
                .child(":"),
            '-' => div()
                .w(s(font_size * 0.48, scale))
                .flex()
                .justify_center()
                .child("-"),
            '/' => div()
                .w(s(font_size * 0.52, scale))
                .flex()
                .justify_center()
                .child("/"),
            ' ' => div().w(s(font_size * 0.30, scale)),
            other => div().child(other.to_string()),
        };
        row = row.child(cell);
    }

    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_helpers_clamp_and_round() {
        assert_eq!(s(100.0, 0.78), px(78.0));
        assert_eq!(s(240.0, 0.78), px(187.0));
        assert_eq!(s(1.0, 0.20), px(1.0));
        assert!((sf(556.0, 0.78) - 433.68).abs() < 0.01);
    }

    #[test]
    fn signed_offset_preserves_negative_values() {
        assert_eq!(so(-4.0, 0.78), px(-3.0));
        assert_eq!(so(-2.5, 0.78), px(-2.0));
        assert_eq!(so(0.0, 0.78), px(0.0));
    }

    #[test]
    fn adaptive_timestamp_color_adapts_to_bright_shader_backdrops() {
        let dark_text = rgba(0x12101AE0);
        let light_text = rgba(0xE8EAF6DC);

        assert_eq!(adaptive_timestamp_color(0.75, true), dark_text);
        assert_eq!(adaptive_timestamp_color(0.45, true), dark_text);
        assert_eq!(adaptive_timestamp_color(0.20, true), light_text);
        assert_eq!(adaptive_timestamp_color(0.85, false), light_text);
    }

    #[test]
    fn format_time_display_switches_elapsed_and_remaining() {
        assert_eq!(format_time_display(126_000, 238_000, false), "02:06");
        assert_eq!(format_time_display(126_000, 238_000, true), "-01:52");
        assert_eq!(format_time_display(250_000, 238_000, true), "-00:00");
    }

    #[test]
    fn format_playback_bar_timestamp_hides_duration_when_remaining() {
        assert_eq!(
            format_playback_bar_timestamp(126_000, 238_000, false),
            "02:06 / 03:58"
        );
        assert_eq!(
            format_playback_bar_timestamp(126_000, 238_000, true),
            "-01:52"
        );
    }
}
