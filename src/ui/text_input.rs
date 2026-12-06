use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Render, ShapedLine, SharedString,
    StatefulInteractiveElement, Styled, TextRun, Window, canvas, div, fill, font, point, px, rgba,
};

use crate::state::DEFAULT_UI_SCALE;
use crate::ui::theme::{self, s};

type SubmitCallback = Rc<dyn Fn(&str, &mut Window, &mut Context<SearchInput>)>;
type ChangeCallback = Rc<dyn Fn(&str, &mut Window, &mut Context<SearchInput>)>;
type EscapeCallback = Rc<dyn Fn(&mut Window, &mut Context<SearchInput>)>;
type ClickCallback = Rc<dyn Fn(&mut Window, &mut Context<SearchInput>)>;

pub const DEFAULT_MAX_INPUT_CHARS: usize = 200;

fn is_disallowed_input_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

/// Strips control characters, NUL bytes, zero-width characters, and Unicode bidi overrides.
pub fn sanitize_input_text(raw: &str) -> String {
    raw.chars()
        .filter(|ch| !is_disallowed_input_char(*ch))
        .collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

pub struct SearchInput {
    pub value: String,
    pub placeholder: SharedString,
    pub ui_scale: f32,
    pub compact: bool,
    pub max_len: usize,
    pub focus_handle: FocusHandle,
    pub on_change: Option<ChangeCallback>,
    pub on_submit: Option<SubmitCallback>,
    pub on_escape: Option<EscapeCallback>,
    pub on_click: Option<ClickCallback>,
    cursor: usize,
    selection_anchor: Option<usize>,
    dragging: bool,
    scroll_x: Rc<Cell<f32>>,
    text_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    last_shaped: Rc<RefCell<Option<ShapedLine>>>,
}

impl SearchInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            value: String::new(),
            placeholder: "Search songs, albums, artists...".into(),
            ui_scale: DEFAULT_UI_SCALE,
            compact: false,
            max_len: DEFAULT_MAX_INPUT_CHARS,
            focus_handle: cx.focus_handle(),
            on_change: None,
            on_submit: None,
            on_escape: None,
            on_click: None,
            cursor: 0,
            selection_anchor: None,
            dragging: false,
            scroll_x: Rc::new(Cell::new(0.0)),
            text_bounds: Rc::new(Cell::new(None)),
            last_shaped: Rc::new(RefCell::new(None)),
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let raw = text.into();
        let clean = sanitize_input_text(&raw);
        self.value = truncate_chars(&clean, self.max_len);
        self.cursor = self.value.len();
        self.selection_anchor = None;
        self.scroll_x.set(0.0);
        cx.notify();
    }

    fn notify_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cb) = self.on_change.clone() {
            let value = self.value.clone();
            cb(&value, window, cx);
        }
    }

    fn selected_range(&self) -> Option<Range<usize>> {
        let anchor = self.selection_anchor?;
        let start = anchor.min(self.cursor).min(self.value.len());
        let end = anchor.max(self.cursor).min(self.value.len());
        (start < end).then_some(start..end)
    }

    fn delete_selection(&mut self) -> bool {
        if let Some(range) = self.selected_range() {
            self.value.replace_range(range.clone(), "");
            self.cursor = range.start;
            self.selection_anchor = None;
            true
        } else {
            self.selection_anchor = None;
            false
        }
    }

    fn replace_selection(&mut self, inserted: &str) -> bool {
        let deleted = self.delete_selection();
        let clean = sanitize_input_text(inserted);
        let current_chars = self.value.chars().count();
        let remaining = self.max_len.saturating_sub(current_chars);
        let bounded = truncate_chars(&clean, remaining);
        if bounded.is_empty() {
            return deleted;
        }
        let idx = self.cursor.min(self.value.len());
        self.value.insert_str(idx, &bounded);
        self.cursor = idx + bounded.len();
        true
    }

    fn prev_char_boundary(&self, idx: usize) -> usize {
        let clamped = idx.min(self.value.len());
        self.value[..clamped]
            .char_indices()
            .next_back()
            .map(|(pos, _)| pos)
            .unwrap_or(0)
    }

    fn next_char_boundary(&self, idx: usize) -> usize {
        let clamped = idx.min(self.value.len());
        self.value[clamped..]
            .chars()
            .next()
            .map(|ch| clamped + ch.len_utf8())
            .unwrap_or(self.value.len())
    }

    fn prev_word_boundary(&self, idx: usize) -> usize {
        let clamped = idx.min(self.value.len());
        let trimmed = self.value[..clamped].trim_end();
        trimmed
            .rfind(char::is_whitespace)
            .map(|pos| pos + 1)
            .unwrap_or(0)
    }

    fn move_cursor(&mut self, target: usize, extend_selection: bool) {
        let clamped = target.min(self.value.len());
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor);
            }
            self.cursor = clamped;
            if self.selection_anchor == Some(self.cursor) {
                self.selection_anchor = None;
            }
        } else {
            self.cursor = clamped;
            self.selection_anchor = None;
        }
    }

    fn index_for_mouse_x(&self, mouse_x: Pixels) -> usize {
        let Some(bounds) = self.text_bounds.get() else {
            return self.value.len();
        };
        let guard = self.last_shaped.borrow();
        let Some(shaped) = guard.as_ref() else {
            return self.value.len();
        };
        let local_x = f32::from(mouse_x) - f32::from(bounds.origin.x) + self.scroll_x.get();
        shaped
            .closest_index_for_x(px(local_x.max(0.0)))
            .min(self.value.len())
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if key == "escape" {
            if let Some(cb) = self.on_escape.clone() {
                cb(window, cx);
            }
            cx.stop_propagation();
            return;
        }

        if key == "enter" {
            let text = self.value.clone();
            if let Some(cb) = self.on_submit.clone() {
                cb(&text, window, cx);
            }
            cx.stop_propagation();
            return;
        }

        if mods.control && key.eq_ignore_ascii_case("a") {
            if !self.value.is_empty() {
                self.selection_anchor = Some(0);
                self.cursor = self.value.len();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if mods.control && key.eq_ignore_ascii_case("c") {
            if let Some(range) = self.selected_range() {
                let selected = self.value[range].to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            cx.stop_propagation();
            return;
        }

        if mods.control && key.eq_ignore_ascii_case("x") {
            if let Some(range) = self.selected_range() {
                let selected = self.value[range].to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                self.delete_selection();
                self.notify_change(window, cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if mods.control && key.eq_ignore_ascii_case("v") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
                && self.replace_selection(&text)
            {
                self.notify_change(window, cx);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        match key {
            "left" => {
                let next = if !mods.shift && let Some(range) = self.selected_range() {
                    range.start
                } else if mods.control {
                    self.prev_word_boundary(self.cursor)
                } else {
                    self.prev_char_boundary(self.cursor)
                };
                self.move_cursor(next, mods.shift);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "right" => {
                let next = if !mods.shift && let Some(range) = self.selected_range() {
                    range.end
                } else {
                    self.next_char_boundary(self.cursor)
                };
                self.move_cursor(next, mods.shift);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "home" => {
                self.move_cursor(0, mods.shift);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "end" => {
                self.move_cursor(self.value.len(), mods.shift);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "backspace" => {
                if !self.delete_selection() && self.cursor > 0 {
                    let start = if mods.control {
                        self.prev_word_boundary(self.cursor)
                    } else {
                        self.prev_char_boundary(self.cursor)
                    };
                    self.value.replace_range(start..self.cursor, "");
                    self.cursor = start;
                }
                self.notify_change(window, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "delete" => {
                if !self.delete_selection() && self.cursor < self.value.len() {
                    let end = self.next_char_boundary(self.cursor);
                    self.value.replace_range(self.cursor..end, "");
                }
                self.notify_change(window, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "space" if !mods.control && !mods.alt && !mods.platform => {
                self.replace_selection(" ");
                self.notify_change(window, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            _ => {}
        }

        if !mods.control
            && !mods.alt
            && !mods.platform
            && let Some(key_char) = &event.keystroke.key_char
        {
            if self.replace_selection(key_char) {
                self.notify_change(window, cx);
                cx.notify();
            }
            cx.stop_propagation();
        }
    }
}

impl Focusable for SearchInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SearchInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = self.ui_scale;
        let compact = self.compact;
        let is_focused = self.focus_handle.is_focused(window);
        let is_empty = self.value.is_empty();
        let font_size = if compact {
            s(11.5, scale)
        } else {
            s(15.0, scale)
        };
        let value_snapshot = self.value.clone();
        let placeholder_snapshot = self.placeholder.clone();
        let cursor = self.cursor.min(value_snapshot.len());
        let selection = self.selected_range();

        let scroll_cell = self.scroll_x.clone();
        let bounds_cell = self.text_bounds.clone();
        let shaped_cell = self.last_shaped.clone();

        div()
            .id("echo-search-input")
            .key_context("SearchInput")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window);
                    if let Some(cb) = this.on_click.clone() {
                        cb(window, cx);
                    }
                    if event.click_count >= 2 && !this.value.is_empty() {
                        this.selection_anchor = Some(0);
                        this.cursor = this.value.len();
                        this.dragging = false;
                    } else {
                        let idx = this.index_for_mouse_x(event.position.x);
                        if event.modifiers.shift {
                            if this.selection_anchor.is_none() {
                                this.selection_anchor = Some(this.cursor);
                            }
                            this.cursor = idx;
                        } else {
                            this.cursor = idx;
                            this.selection_anchor = Some(idx);
                            this.dragging = true;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if event.dragging() && this.dragging {
                    let idx = this.index_for_mouse_x(event.position.x);
                    if idx != this.cursor {
                        this.cursor = idx;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging {
                        this.dragging = false;
                        if this.selection_anchor == Some(this.cursor) {
                            this.selection_anchor = None;
                        }
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging {
                        this.dragging = false;
                        if this.selection_anchor == Some(this.cursor) {
                            this.selection_anchor = None;
                        }
                        cx.notify();
                    }
                }),
            )
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .h(if compact {
                s(28.0, scale)
            } else {
                s(38.0, scale)
            })
            .px(if compact {
                s(8.0, scale)
            } else {
                s(16.0, scale)
            })
            .rounded(if compact {
                s(8.0, scale)
            } else {
                s(19.0, scale)
            })
            .bg({
                let focus_t = crate::ui::motion::transition_delayed(
                    "search-input-focus",
                    is_focused,
                    40.0,
                    200.0,
                );
                crate::ui::motion::lerp_rgba(
                    theme::glass_surface_hover(),
                    theme::active_pill(),
                    focus_t * 0.35,
                )
            })
            .border_1()
            .border_color({
                let focus_t = crate::ui::motion::transition_delayed(
                    "search-input-focus",
                    is_focused,
                    40.0,
                    200.0,
                );
                crate::ui::motion::lerp_rgba(
                    theme::glass_border(),
                    theme::focus_ring(),
                    focus_t,
                )
            })
            .cursor_text()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                bounds_cell.set(Some(bounds));
                                bounds
                            },
                            move |bounds, _, window, cx| {
                                let display: SharedString = if is_empty {
                                    placeholder_snapshot.clone()
                                } else {
                                    value_snapshot.clone().into()
                                };
                                let color = if is_empty {
                                    theme::text_muted()
                                } else {
                                    theme::text_primary()
                                };
                                let run = TextRun {
                                    len: display.len(),
                                    font: font(theme::FONT_FAMILY),
                                    color: color.into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let shaped = window.text_system().shape_line(
                                    display,
                                    font_size,
                                    &[run],
                                    None,
                                );

                                let view_w = f32::from(bounds.size.width).max(1.0);
                                let line_h = if compact {
                                    s(16.0, scale)
                                } else {
                                    s(22.0, scale)
                                };
                                let origin_y =
                                    bounds.origin.y + (bounds.size.height - line_h) * 0.5;

                                let mut scroll = scroll_cell.get();
                                if is_empty {
                                    scroll = 0.0;
                                    *shaped_cell.borrow_mut() = None;
                                } else {
                                    let cursor_x = f32::from(shaped.x_for_index(cursor));
                                    let max_scroll = (f32::from(shaped.width) - view_w + 4.0).max(0.0);
                                    if cursor_x < scroll {
                                        scroll = cursor_x;
                                    } else if cursor_x > scroll + view_w - 4.0 {
                                        scroll = cursor_x - view_w + 4.0;
                                    }
                                    scroll = scroll.clamp(0.0, max_scroll);
                                    *shaped_cell.borrow_mut() = Some(shaped.clone());
                                }
                                scroll_cell.set(scroll);

                                if let Some(range) = selection.clone() {
                                    let x1 = f32::from(shaped.x_for_index(range.start)) - scroll;
                                    let x2 = f32::from(shaped.x_for_index(range.end)) - scroll;
                                    let sel_bounds = Bounds {
                                        origin: point(bounds.origin.x + px(x1), origin_y),
                                        size: gpui::size(px((x2 - x1).max(2.0)), line_h),
                                    };
                                    window.paint_quad(fill(sel_bounds, rgba(0x939CFF55)));
                                }

                                let draw_origin = point(bounds.origin.x - px(scroll), origin_y);
                                let _ = shaped.paint(draw_origin, line_h, window, cx);

                                if is_focused {
                                    let caret_x = if is_empty {
                                        0.0
                                    } else {
                                        f32::from(shaped.x_for_index(cursor)) - scroll
                                    };
                                    let caret_bounds = Bounds {
                                        origin: point(
                                            bounds.origin.x + px(caret_x),
                                            origin_y + if compact { s(1.5, scale) } else { s(2.0, scale) },
                                        ),
                                        size: gpui::size(
                                            s(2.0, scale),
                                            if compact { s(13.0, scale) } else { s(18.0, scale) },
                                        ),
                                    };
                                    window.paint_quad(fill(caret_bounds, theme::text_primary()));
                                }
                            },
                        )
                        .size_full(),
                    ),
            )
            .when(!is_empty, |el| {
                let btn = div()
                    .id("search-clear-btn")
                    .px(if compact { s(6.0, scale) } else { s(8.0, scale) })
                    .py(if compact { s(1.0, scale) } else { s(2.0, scale) })
                    .rounded(if compact { s(6.0, scale) } else { s(10.0, scale) })
                    .text_size(if compact { s(10.5, scale) } else { s(12.0, scale) })
                    .text_color(theme::text_secondary())
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.value.clear();
                        this.cursor = 0;
                        this.selection_anchor = None;
                        this.scroll_x.set(0.0);
                        this.notify_change(window, cx);
                        this.focus_handle.focus(window);
                        cx.notify();
                    }))
                    .child("Clear");
                el.child(theme::apply_smooth_hover(
                    btn,
                    "search-clear-btn",
                    theme::transparent(),
                    theme::active_pill(),
                ))
            })
    }
}
