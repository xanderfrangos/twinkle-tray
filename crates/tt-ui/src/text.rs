//! Wrapped text that keeps right-to-left lines in order (check G3, plan
//! section 4.5).
//!
//! GPUI 0.3.0 wraps a paragraph after laying it out on one line, by walking
//! the glyphs from left to right. Right-to-left text is laid out from right to
//! left, so the walk meets the end of a Hebrew or Arabic sentence first and the
//! wrapped paragraph starts with its last line (GPUI issue 438). Its line
//! breaks also skip the Thai word list, so Thai, which has no spaces, only
//! breaks where a line overflows.
//!
//! [`Paragraph`] breaks the text into lines itself, in reading order, and
//! draws each line as one GPUI line. A single line is laid out by DirectWrite,
//! which orders mixed Arabic, Hebrew and Latin text the same way Chromium does
//! with no `dir` attribute, so every line reads right and the lines run top to
//! bottom in the order of the text. Line breaks come from ICU4X, the library
//! GPUI already uses, with its Thai, Lao, Khmer and Burmese dictionaries.
//!
//! Use it wherever text can wrap, in place of `div().child(text)`:
//!
//! ```ignore
//! div().w(px(300.)).text_size(px(14.)).child(paragraph(t.t("SETTINGS_GENERAL_ACRYLIC_DESC")))
//! ```
//!
//! It takes its font, size, colour, line height, alignment and `whitespace_nowrap`
//! from the parent like GPUI's text does, and sizes the same way: the width it
//! is given (or one line's width, if narrower), and one line height per line.
//! It is display-only: no selection, caret or hit testing, no truncation or
//! `line_clamp`, and one style for the whole text.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    LineLayout, Pixels, ShapedLine, SharedString, Size, Style, TextAlign, TextRun, WhiteSpace,
    Window,
};
use icu_segmenter::{GraphemeClusterSegmenter, LineSegmenter};

/// Display-only text that wraps in reading order. See the [module docs](self).
pub struct Paragraph {
    text: SharedString,
    id: Option<ElementId>,
}

/// A [`Paragraph`] of `text`.
pub fn paragraph(text: impl Into<SharedString>) -> Paragraph {
    Paragraph::new(text)
}

impl Paragraph {
    /// A paragraph of `text`. Screen readers skip it until it has an id, as
    /// they do GPUI's text.
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            id: None,
        }
    }

    /// Gives the paragraph an id, which makes it a label for screen readers.
    pub fn with_id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = Some(id.into());
        self
    }
}

/// One line of the source text (split at `\n`), laid out once on one line to
/// measure its parts.
struct HardLine {
    /// Where the line is in the whole text.
    range: Range<usize>,
    /// The width the line takes unwrapped.
    width: Pixels,
    /// The width of each byte of the line, by [`advances`].
    advance: Vec<f32>,
    /// Where a shaped cluster starts, one more entry than the line has bytes.
    cluster_start: Vec<bool>,
}

/// The lines the text was broken into for one width.
struct Wrapped {
    wrap_width: Option<Pixels>,
    /// Each line as drawn: trailing spaces left out, and direction marks
    /// added by [`line_with_context`].
    lines: Vec<SharedString>,
    size: Size<Pixels>,
}

/// What [`Paragraph`] keeps between its layout phases.
pub struct ParagraphState {
    text: SharedString,
    run: TextRun,
    font_size: Pixels,
    line_height: Pixels,
    text_align: TextAlign,
    wrap: bool,
    hard_lines: Option<Vec<HardLine>>,
    last: Option<Wrapped>,
}

impl ParagraphState {
    /// Lays out each line of the text on one line, once.
    fn hard_lines(&mut self, window: &Window) {
        if self.hard_lines.is_some() {
            return;
        }
        let (text, run, font_size) = (&self.text, &self.run, self.font_size);
        self.hard_lines = Some({
            let mut start = 0;
            text.split('\n')
                .map(|line| {
                    let range = start..start + line.len();
                    start = range.end + 1;
                    let run = TextRun {
                        len: line.len(),
                        ..run.clone()
                    };
                    let layout = window
                        .text_system()
                        .layout_line(line, font_size, &[run], None);
                    let (advance, cluster_start) = advances(&layout, line.len());
                    HardLine {
                        range,
                        width: layout.width,
                        advance,
                        cluster_start,
                    }
                })
                .collect()
        });
    }

    /// Breaks the text into lines for `wrap_width` (none: one line per `\n`)
    /// and keeps them for painting.
    fn wrap(&mut self, wrap_width: Option<Pixels>, window: &Window) -> Size<Pixels> {
        let line_height = self.line_height;
        let width_limit = wrap_width.map(f32::from);
        let mut lines = Vec::new();
        let mut size = Size::<Pixels>::default();
        self.hard_lines(window);
        for hard in self.hard_lines.iter().flatten() {
            let line = &self.text[hard.range.clone()];
            let count = lines.len();
            lines.extend(
                wrap_lines(line, width_limit, &hard.advance, &hard.cluster_start)
                    .into_iter()
                    .map(|range| line_with_context(line, range).into()),
            );
            // As GPUI measures its own wrapped text
            let width = wrap_width.map_or(hard.width, |limit| limit.min(hard.width));
            size.width = size.width.max(width).ceil();
            size.height += line_height * (lines.len() - count) as f32;
        }
        self.last = Some(Wrapped {
            wrap_width,
            lines,
            size,
        });
        size
    }
}

impl Element for Paragraph {
    type RequestLayoutState = Rc<RefCell<ParagraphState>>;
    type PrepaintState = Vec<ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        self.id.clone()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.id.as_ref().map(|_| accesskit::Role::Label)
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_value(self.text.to_string());
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        // The same style and sizes GPUI's text element uses
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(
            text_style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let state = Rc::new(RefCell::new(ParagraphState {
            run: text_style.to_run(self.text.len()),
            text: self.text.clone(),
            font_size,
            line_height,
            text_align: text_style.text_align,
            wrap: text_style.white_space == WhiteSpace::Normal,
            hard_lines: None,
            last: None,
        }));
        let measured = state.clone();
        let layout_id =
            window.request_measured_layout(Style::default(), move |known, available, window, _| {
                let mut state = measured.borrow_mut();
                let wrap_width = if state.wrap {
                    known.width.or(match available.width {
                        AvailableSpace::Definite(width) => Some(width),
                        _ => None,
                    })
                } else {
                    None
                };
                state.wrap(wrap_width, window)
            });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let mut state = state.borrow_mut();
        let wrap_width = state.wrap.then_some(bounds.size.width);
        // Layout may have measured other widths after the one it chose; wrap
        // again unless the last measurement is the one in `bounds`.
        let close = |a: Pixels, b: Pixels| (f32::from(a) - f32::from(b)).abs() < 0.5;
        let reuse = state
            .last
            .as_ref()
            .is_some_and(|last| match (last.wrap_width, wrap_width) {
                (None, None) => true,
                (Some(a), Some(b)) => close(a, b) || close(last.size.width, b),
                _ => false,
            });
        if !reuse {
            state.wrap(wrap_width, window);
        }
        let Some(last) = state.last.as_ref() else {
            return Vec::new();
        };
        last.lines
            .iter()
            .map(|line| {
                let run = TextRun {
                    len: line.len(),
                    ..state.run.clone()
                };
                window
                    .text_system()
                    .shape_line(line.clone(), state.font_size, &[run], None)
            })
            .collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        lines: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let state = state.borrow();
        let mut origin = bounds.origin;
        for line in lines.iter() {
            let _ = line.paint(
                origin,
                state.line_height,
                state.text_align,
                Some(bounds.size.width),
                window,
                cx,
            );
            origin.y += state.line_height;
        }
    }
}

/// The width of each byte of a line laid out on one line (the cluster
/// starting there; zero inside a cluster), and where clusters start.
///
/// Glyphs are placed left to right whatever the direction, so a glyph's width
/// is the gap to the next glyph to its right. For left-to-right text this adds
/// up to the same widths GPUI's own wrapping uses.
fn advances(layout: &LineLayout, len: usize) -> (Vec<f32>, Vec<bool>) {
    let mut glyphs: Vec<(f32, usize)> = layout
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .map(|glyph| (f32::from(glyph.position.x), glyph.index))
        .collect();
    glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut advance = vec![0.0; len];
    let mut cluster_start = vec![false; len + 1];
    cluster_start[0] = true;
    cluster_start[len] = true;
    let end = f32::from(layout.width);
    for (ix, &(x, index)) in glyphs.iter().enumerate() {
        let next = glyphs.get(ix + 1).map_or(end, |next| next.0);
        if index < len {
            advance[index] += next - x;
            cluster_start[index] = true;
        }
    }
    (advance, cluster_start)
}

/// A strong direction, as the bidi algorithm resolves it next to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strong {
    Left,
    Right,
    /// Right, and Arabic: European digits after it count as Arabic ones.
    Arabic,
}

/// The direction the bidi algorithm gives the text before `at` (`before`)
/// or from `at` on, as far as the characters at a line's edge see it: the
/// nearest letter, or digits, which count as right to left (rule N1) unless
/// they're European digits after a left-to-right letter (rule W7). `None` is
/// the start or end of the paragraph, which counts as left to right.
fn direction_at(text: &str, at: usize, before: bool) -> Option<Strong> {
    use unicode_bidi::{BidiClass, bidi_class};
    // The nearest letter before `at`, or the paragraph's direction
    let letter_before = |at: usize| {
        text[..at].chars().rev().find_map(|c| match bidi_class(c) {
            BidiClass::L => Some(Strong::Left),
            BidiClass::R => Some(Strong::Right),
            BidiClass::AL => Some(Strong::Arabic),
            _ => None,
        })
    };
    let resolve = |(index, c): (usize, char)| match bidi_class(c) {
        BidiClass::L => Some(Strong::Left),
        BidiClass::R | BidiClass::AN => Some(Strong::Right),
        BidiClass::AL => Some(Strong::Arabic),
        BidiClass::EN => Some(match letter_before(index) {
            None | Some(Strong::Left) => Strong::Left,
            Some(_) => Strong::Right,
        }),
        _ => None,
    };
    if before {
        // Digits at the start of a line after Arabic are Arabic digits (W2)
        if letter_before(at) == Some(Strong::Arabic) {
            return Some(Strong::Arabic);
        }
        text[..at].char_indices().rev().find_map(resolve)
    } else {
        text[at..]
            .char_indices()
            .map(|(index, c)| (at + index, c))
            .find_map(resolve)
    }
}

/// `text[line]`, with an invisible direction mark at either end where the
/// text around the line runs right to left.
///
/// Chromium orders each line with the direction of the whole paragraph, so
/// punctuation at a line's edge, between two Hebrew words, goes with them.
/// Laid out alone, the same punctuation only sees the line's end, which
/// counts as left to right, and moves to the other side. A right-to-left
/// mark (or an Arabic letter mark) stands in for the text beyond the line.
pub fn line_with_context(text: &str, line: Range<usize>) -> String {
    const RLM: char = '\u{200F}';
    const ALM: char = '\u{061C}';
    let mut out = String::with_capacity(line.len() + 6);
    match direction_at(text, line.start, true) {
        Some(Strong::Arabic) => out.push(ALM),
        Some(Strong::Right) => out.push(RLM),
        _ => {}
    }
    out.push_str(&text[line.clone()]);
    if matches!(
        direction_at(text, line.end, false),
        Some(Strong::Right | Strong::Arabic)
    ) {
        out.push(RLM);
    }
    out
}

/// Where a line may break in `text`, by Unicode's rules (UAX 14) and, for
/// Thai, Lao, Khmer and Burmese, ICU's word lists. Byte offsets, without 0,
/// ending with `text.len()`.
pub fn break_opportunities(text: &str) -> Vec<usize> {
    LineSegmenter::new_dictionary(Default::default())
        .segment_str(text)
        .filter(|&index| index > 0)
        .collect()
}

/// Spaces that hang past the end of a line, as CSS lets them (and the
/// `\r` of a `\r\n`).
fn is_hanging_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\u{3000}')
}

/// Breaks one line of text (no `\n`) into lines no wider than `wrap_width`,
/// in reading order.
///
/// `advance` is the width of each byte (see [`advances`]) and `cluster_start`
/// marks the byte offsets, `0..=text.len()`, that start a shaped cluster; a
/// line never breaks inside one. Lines break at [`break_opportunities`], or
/// between grapheme clusters when one word is wider than the line. Trailing
/// spaces don't count towards a line's width and are left out of its range.
/// Empty text, or no width, gives one line.
pub fn wrap_lines(
    text: &str,
    wrap_width: Option<f32>,
    advance: &[f32],
    cluster_start: &[bool],
) -> Vec<Range<usize>> {
    debug_assert_eq!(advance.len(), text.len());
    debug_assert_eq!(cluster_start.len(), text.len() + 1);
    let trim = |range: Range<usize>| {
        range.start..range.start + text[range].trim_end_matches(is_hanging_space).len()
    };
    let Some(wrap_width) = wrap_width else {
        return vec![trim(0..text.len())];
    };
    if text.is_empty() {
        return vec![Range::default()];
    }
    // `prefix[i]` is the width of `text[..i]`
    let mut prefix = Vec::with_capacity(text.len() + 1);
    prefix.push(0.0f32);
    for width in advance {
        prefix.push(prefix.last().copied().unwrap_or_default() + width);
    }
    let width = |range: Range<usize>| {
        let range = trim(range);
        prefix[range.end] - prefix[range.start]
    };
    // Rounding in the glyph positions mustn't push a line that fits over
    const EPSILON: f32 = 0.01;
    let fits = |range: Range<usize>| width(range) <= wrap_width + EPSILON;

    let breaks: Vec<usize> = break_opportunities(text)
        .into_iter()
        .filter(|&index| cluster_start[index])
        .collect();
    let mut lines = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let after = breaks.partition_point(|&index| index <= start);
        let mut end = None;
        for &index in &breaks[after..] {
            if !fits(start..index) {
                break;
            }
            end = Some(index);
        }
        let end = end.unwrap_or_else(|| {
            // One word is wider than the line: break it between grapheme
            // clusters, at least one per line, as GPUI and Chromium's
            // `overflow-wrap: anywhere` do.
            let word_end = breaks.get(after).copied().unwrap_or(text.len());
            let mut end = None;
            for index in GraphemeClusterSegmenter::new().segment_str(&text[start..word_end]) {
                let index = start + index;
                if index <= start || !cluster_start[index] {
                    continue;
                }
                if end.is_some() && !fits(start..index) {
                    break;
                }
                end = Some(index);
            }
            end.unwrap_or(word_end)
        });
        lines.push(trim(start..end));
        start = end;
    }
    lines
}

/// Kerning on, for a window's root element. GPUI 0.3.0 always sets its own
/// DirectWrite font features (ligatures) on Windows and leaves `kern` out,
/// so text is wider than Chromium draws it and wraps in other places.
pub fn kerning() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("kern".into(), 1)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 10 wide and its own cluster.
    fn measure(text: &str) -> (Vec<f32>, Vec<bool>) {
        let mut advance = vec![0.0; text.len()];
        let mut cluster_start = vec![false; text.len() + 1];
        for (index, _) in text.char_indices() {
            advance[index] = 10.0;
            cluster_start[index] = true;
        }
        cluster_start[text.len()] = true;
        (advance, cluster_start)
    }

    fn wrap(text: &str, width: f32) -> Vec<&str> {
        let (advance, cluster_start) = measure(text);
        wrap_lines(text, Some(width), &advance, &cluster_start)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn latin_wraps_at_spaces() {
        assert_eq!(wrap("one two three", 70.0), ["one two", "three"]);
        assert_eq!(wrap("one two three", 1000.0), ["one two three"]);
        // A trailing space hangs, so "one two " fits in 70
        assert_eq!(wrap("one two ", 70.0), ["one two"]);
    }

    #[test]
    fn right_to_left_lines_stay_in_reading_order() {
        // GPUI's own test case: the first line is the first word
        assert_eq!(wrap("אבג דהו", 40.0), ["אבג", "דהו"]);
        let text = "שחזור רמת הבהירות האחרונה הידועה";
        assert_eq!(
            wrap(text, 110.0),
            ["שחזור רמת", "הבהירות", "האחרונה", "הידועה"]
        );
        let arabic = "تمكين أو تعطيل تأثير التمويه";
        assert_eq!(wrap(arabic, 140.0), ["تمكين أو تعطيل", "تأثير التمويه"]);
    }

    #[test]
    fn mixed_latin_and_right_to_left() {
        assert_eq!(wrap("a אבג b", 40.0), ["a", "אבג", "b"]);
        assert_eq!(wrap("a אבג b", 50.0), ["a אבג", "b"]);
        let text = "הפעלת Twinkle Tray.";
        assert_eq!(wrap(text, 120.0), ["הפעלת", "Twinkle", "Tray."]);
        assert_eq!(wrap(text, 130.0), ["הפעלת Twinkle", "Tray."]);
    }

    #[test]
    fn long_words_break_between_graphemes() {
        assert_eq!(wrap("abcdefgh", 30.0), ["abc", "def", "gh"]);
        assert_eq!(wrap("ab abcdefgh", 50.0), ["ab", "abcde", "fgh"]);
        // Narrower than one character: one per line
        assert_eq!(wrap("abc", 5.0), ["a", "b", "c"]);
        // A combining mark stays with its letter
        assert_eq!(wrap("e\u{301}e\u{301}", 10.0), ["e\u{301}", "e\u{301}"]);
    }

    #[test]
    fn never_breaks_inside_a_shaped_cluster() {
        let text = "ab cd";
        let (advance, mut cluster_start) = measure(text);
        // Pretend shaping joined "b c" into one cluster starting at "b"
        cluster_start[2] = false;
        cluster_start[3] = false;
        let lines: Vec<_> = wrap_lines(text, Some(40.0), &advance, &cluster_start)
            .into_iter()
            .map(|range| &text[range])
            .collect();
        // Without the cluster this would be "ab", "cd"
        assert_eq!(lines, ["ab c", "d"]);
    }

    #[test]
    fn thai_breaks_between_words() {
        // th.json's SETTINGS_GENERAL_ACRYLIC_DESC up to "ใน Twinkle Tray"
        let words = [
            "เปิด",
            "หรือ",
            "ปิด",
            "การ",
            "เบลอ",
            "เบื้อง",
            "หลัง",
            "พื้น",
            "หลัง",
            "โปร่งใส",
        ];
        let text = words.concat();
        let text = text.as_str();
        let breaks = break_opportunities(text);
        // A break after every word, from ICU's Thai dictionary, and none inside
        let ends: Vec<usize> = words
            .iter()
            .scan(0, |end, word| {
                *end += word.len();
                Some(*end)
            })
            .collect();
        assert_eq!(breaks, ends);
        let (advance, cluster_start) = measure(text);
        let lines = wrap_lines(text, Some(120.0), &advance, &cluster_start);
        assert!(lines.len() > 1);
        for line in lines {
            assert!(
                breaks.contains(&line.end),
                "{:?} ends inside a word",
                &text[line]
            );
        }
    }

    #[test]
    fn lines_keep_the_paragraph_direction_at_their_edges() {
        const RLM: char = '\u{200F}';
        const ALM: char = '\u{061C}';
        let context = |text: &str, line: &str| {
            let start = text.find(line).unwrap();
            line_with_context(text, start..start + line.len())
        };
        // Latin text, or a whole paragraph, is left alone
        let text = "one, two three";
        assert_eq!(context(text, "one,"), "one,");
        assert_eq!(context(text, "two three"), "two three");
        assert_eq!(context("אבג.", "אבג."), "אבג.");
        // he.json: the quote and comma that end a line go with the Hebrew
        let text = "לכל צג (לדוגמה \"צג שמאלי\", \"צג אמצעי\")";
        assert_eq!(
            context(text, "לכל צג (לדוגמה \"צג שמאלי\","),
            format!("לכל צג (לדוגמה \"צג שמאלי\",{RLM}")
        );
        assert_eq!(
            context(text, "\"צג אמצעי\")"),
            format!("{RLM}\"צג אמצעי\")")
        );
        // Arabic before a line: its digits are Arabic digits
        assert_eq!(context("شاشة 12", "12"), format!("{ALM}12"));
        // Hebrew around a Latin line
        assert_eq!(
            context("אבג Twinkle Tray דהו", "Twinkle Tray"),
            format!("{RLM}Twinkle Tray{RLM}")
        );
        // European digits after Latin count as Latin
        assert_eq!(context("abc, 12 אבג", "abc,"), "abc,");
        assert_eq!(context("אבג, 12 abc", "אבג,"), format!("אבג,{RLM}"));
    }

    #[test]
    fn empty_and_whitespace_only() {
        assert_eq!(wrap("", 100.0), [""]);
        assert_eq!(wrap("   ", 100.0), [""]);
        assert_eq!(wrap("   ", 5.0), [""]);
        let (advance, cluster_start) = measure("");
        assert_eq!(
            wrap_lines("", None, &advance, &cluster_start),
            [Range::default()]
        );
    }

    #[test]
    fn no_width_gives_one_line() {
        let text = "one two three ";
        let (advance, cluster_start) = measure(text);
        let lines = wrap_lines(text, None, &advance, &cluster_start);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0], 0..13);
    }
}
