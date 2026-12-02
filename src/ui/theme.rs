use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Background, BoxShadow, Context, Hsla, IntoElement,
    ObjectFit, ParentElement, Pixels, Render, RenderImage, Rgba, SharedString, Size, Styled,
    StyledImage as _, Window, div, hsla, img, linear_color_stop, linear_gradient, point, px, rgba,
};

use crate::models::AmbientPalette;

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

pub fn frosted_glass_layers(
    frosted: Option<Arc<RenderImage>>,
    viewport: Size<Pixels>,
    align_bottom: bool,
    shader_visible: bool,
) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .when(!shader_visible, |container| {
            container.when_some(frosted, |el, render_img| {
                el.child(
                    img(render_img)
                        .w(viewport.width)
                        .h(viewport.height)
                        .object_fit(ObjectFit::Cover)
                        .absolute()
                        .left_0()
                        .when(align_bottom, |i| i.bottom_0())
                        .when(!align_bottom, |i| i.top_0()),
                )
            })
        })
        .child(div().absolute().inset_0().bg(if shader_visible {
            rgba(0xFFFFFF0C)
        } else {
            rgba(0x16122424)
        }))
        .child(div().absolute().inset_0().bg(glass_sheen()))
        .into_any_element()
}

pub fn active_pill() -> Rgba {
    rgba(0x939CFF38)
}

pub fn accent_seeker() -> Rgba {
    rgba(0x7B5CFAFF)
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
}
