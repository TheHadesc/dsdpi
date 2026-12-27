use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Role, ShapedLine, SharedString,
    TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb,
    rgba, size,
};

const MAX_BYTES: usize = 2048;

pub struct Address {
    pub focus: FocusHandle,
    pub text: String,
    label: &'static str,
    cursor: usize,
    anchor: usize,
    marked: Option<Range<usize>>,
    layout: Rc<RefCell<Option<(ShapedLine, Pixels)>>>,
}

impl Address {
    pub fn new(focus: FocusHandle) -> Self {
        Self {
            focus,
            text: String::new(),
            label: "HTTPS site adresi",
            cursor: 0,
            anchor: 0,
            marked: None,
            layout: Rc::default(),
        }
    }

    pub fn domains(focus: FocusHandle, label: &'static str, text: &str) -> Self {
        Self {
            label,
            text: text.to_owned(),
            cursor: text.len(),
            anchor: text.len(),
            ..Self::new(focus)
        }
    }

    pub(crate) fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.marked = None;
    }

    fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    fn byte_at(&self, utf16: usize) -> usize {
        byte_at(&self.text, utf16)
    }

    fn utf16_at(&self, byte: usize) -> usize {
        self.text[..byte].encode_utf16().count()
    }

    fn click_index(&self, x: Pixels) -> usize {
        let mut index = self
            .layout
            .borrow()
            .as_ref()
            .map_or(self.text.len(), |(line, origin)| {
                line.closest_index_for_x(x - *origin).min(self.text.len())
            });
        while !self.text.is_char_boundary(index) {
            index -= 1;
        }
        index
    }
}

fn byte_at(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > utf16 {
            return byte;
        }
    }
    text.len()
}

fn replace_in_text(
    text: &mut String,
    range: Range<usize>,
    input: &str,
    domains: bool,
) -> Option<Range<usize>> {
    let budget = MAX_BYTES.saturating_sub(text.len() - range.len());
    let input = input.trim_matches(['\r', '\n', '\t']);
    let normalized;
    let input = if domains {
        normalized = input.replace("\r\n", ",").replace(['\n', '\r', '\t'], ",");
        if normalized.len() > budget {
            return None;
        }
        normalized.as_str()
    } else {
        input
    };
    let mut end = input.len().min(budget);
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    let input: String = input[..end].chars().filter(|ch| !ch.is_control()).collect();
    let start = range.start;
    text.replace_range(range, &input);
    Some(start..start + input.len())
}

fn ignore_key_modifiers(alt: bool, platform: bool) -> bool {
    alt || platform
}

impl Address {
    fn replace(&mut self, range: Range<usize>, input: &str) -> Range<usize> {
        let start = range.start;
        let Some(inserted) = replace_in_text(
            &mut self.text,
            range,
            input,
            self.label != "HTTPS site adresi",
        ) else {
            return start..start;
        };
        self.cursor = inserted.end;
        self.anchor = self.cursor;
        inserted
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if ignore_key_modifiers(stroke.modifiers.alt, stroke.modifiers.platform) {
            return;
        }
        let key = stroke.key.as_str();
        let left = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        let selection = self.selection();
        if stroke.modifiers.control {
            match key {
                "a" => {
                    self.anchor = 0;
                    self.cursor = self.text.len();
                }
                "c" | "x" if !selection.is_empty() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.text[selection.clone()].to_owned(),
                    ));
                    if key == "x" {
                        self.replace(selection, "");
                    }
                }
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace(selection, text.trim());
                    }
                }
                _ => return,
            }
        } else {
            match key {
                "backspace" | "delete" => {
                    let range = if !selection.is_empty() {
                        selection
                    } else if key == "backspace" {
                        left..self.cursor
                    } else {
                        self.cursor..right
                    };
                    self.replace(range, "");
                }
                "left" | "right" | "home" | "end" => {
                    self.cursor = match key {
                        "home" => 0,
                        "end" => self.text.len(),
                        "left" if !stroke.modifiers.shift && !selection.is_empty() => {
                            selection.start
                        }
                        "right" if !stroke.modifiers.shift && !selection.is_empty() => {
                            selection.end
                        }
                        "left" => left,
                        _ => right,
                    };
                    if !stroke.modifiers.shift {
                        self.anchor = self.cursor;
                    }
                }
                _ => return,
            }
        }
        self.unmark_text(window, cx);
        cx.stop_propagation();
    }
}

impl EntityInputHandler for Address {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let start = self.byte_at(range.start);
        let end = self.byte_at(range.end).max(start);
        *adjusted = Some(self.utf16_at(start)..self.utf16_at(end));
        Some(self.text[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.selection();
        Some(UTF16Selection {
            range: self.utf16_at(range.start)..self.utf16_at(range.end),
            reversed: self.cursor < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|range| self.utf16_at(range.start)..self.utf16_at(range.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_and_mark_text_in_range(range, text, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| {
                let start = self.byte_at(range.start);
                start..self.byte_at(range.end).max(start)
            })
            .or_else(|| self.marked.take())
            .unwrap_or_else(|| self.selection());
        let inserted = self.replace(range, text);
        self.marked = selection
            .as_ref()
            .and_then(|_| (!inserted.is_empty()).then_some(inserted.clone()));
        if let Some(selection) = selection {
            let start = self.utf16_at(inserted.start);
            self.anchor = self
                .byte_at(start.saturating_add(selection.start))
                .min(inserted.end);
            self.cursor = self
                .byte_at(start.saturating_add(selection.end))
                .min(inserted.end);
        }
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.utf16_at(self.cursor))
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.anchor = self.byte_at(range.start);
        self.cursor = self.byte_at(range.end);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }
}

impl Render for Address {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focus = self.focus.clone();
        let focused = focus.is_focused(window);
        let selection = self.marked.clone().unwrap_or_else(|| self.selection());
        let cursor = self.cursor;
        let empty = self.text.is_empty();
        let display: SharedString = if empty {
            if self.label == "HTTPS site adresi" {
                "https://ornek.com"
            } else {
                "ornek.com, site.org"
            }
            .into()
        } else {
            self.text.clone().into()
        };
        let layout = self.layout.clone();
        div()
            .id(self.label)
            .role(Role::TextInput)
            .aria_label(self.label)
            .aria_value(self.text.clone())
            .track_focus(&self.focus)
            .h(px(38.))
            .min_w_0()
            .w_full()
            .px(px(9.))
            .rounded(px(9.))
            .bg(rgba(0x00000045))
            .border_1()
            .border_color(rgba(0xffffff24))
            .focus_visible(|style| style.border_color(rgb(0xffb59c)))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.cursor = this.click_index(event.position.x);
                    if !event.modifiers.shift {
                        this.anchor = this.cursor;
                    }
                    this.unmark_text(window, cx);
                }),
            )
            .on_key_down(cx.listener(Self::key))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
                        let run = TextRun {
                            len: display.len(),
                            font: window.text_style().font(),
                            color: rgb(if empty { 0xa4aebb } else { 0xf2f5fa }).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = window
                            .text_system()
                            .shape_line(display, px(13.), &[run], None);
                        let cursor_x = if empty {
                            px(0.)
                        } else {
                            line.x_for_index(cursor)
                        };
                        let offset = if focused {
                            (cursor_x - bounds.size.width + px(3.)).max(px(0.))
                        } else {
                            px(0.)
                        };
                        let origin = point(bounds.left() - offset, bounds.center().y - px(8.5));
                        if focused && !selection.is_empty() {
                            let start = line.x_for_index(selection.start);
                            let end = line.x_for_index(selection.end);
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + start, origin.y),
                                    size(end - start, px(17.)),
                                ),
                                rgba(0xd977577a),
                            ));
                        }
                        let _ = line.paint(origin, px(17.), TextAlign::Left, None, window, cx);
                        if focused && selection.is_empty() {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(origin.x + cursor_x, origin.y),
                                    size(px(1.), px(17.)),
                                ),
                                rgb(0xffb59c),
                            ));
                        }
                        *layout.borrow_mut() = Some((line, origin.x));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_BYTES, byte_at, ignore_key_modifiers, replace_in_text};

    #[test]
    fn utf16_offsets_land_on_utf8_boundaries() {
        let text = "a😀ç";
        assert_eq!(
            (0..=5).map(|i| byte_at(text, i)).collect::<Vec<_>>(),
            [0, 1, 1, 5, 7, 7]
        );
    }

    #[test]
    fn domains_replace_normalizes_crlf_and_rejects_over_budget_paste() {
        let mut text = String::from("mevcut.org");
        let len = text.len();
        assert_eq!(
            replace_in_text(&mut text, 0..len, "ornek.com\r\nsite.org\n", true),
            Some(0..18)
        );
        assert_eq!(text, "ornek.com,site.org");

        let oversized = "a".repeat(MAX_BYTES + 1);
        let len = text.len();
        assert_eq!(replace_in_text(&mut text, 0..len, &oversized, true), None);
        assert_eq!(text, "ornek.com,site.org");
    }

    #[test]
    fn replace_handles_over_limit_deletion_and_utf8_truncation() {
        let mut text = "a".repeat(MAX_BYTES + 10);
        assert_eq!(replace_in_text(&mut text, 0..5, "", true), Some(0..0));
        assert_eq!(text.len(), MAX_BYTES + 5);

        let mut url = "a".repeat(MAX_BYTES - 1);
        let len = url.len();
        assert_eq!(
            replace_in_text(&mut url, len..len, "ç", false),
            Some(MAX_BYTES - 1..MAX_BYTES - 1)
        );
        assert_eq!(url.len(), MAX_BYTES - 1);
    }

    #[test]
    fn alt_and_platform_modifiers_are_ignored() {
        assert!(ignore_key_modifiers(true, false));
        assert!(ignore_key_modifiers(false, true));
        assert!(!ignore_key_modifiers(false, false));
    }
}
