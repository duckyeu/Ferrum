//! A single-line text field without any drawing or platform code.
//!
//! Offsets are byte positions on grapheme boundaries. The caret is where typing happens
//! and the anchor is the other end of the selection.
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
use zeroize::{Zeroize, Zeroizing};

/// Longer input is cut, the same bound the browser controller applies to addresses.
pub const LIMIT: usize = 8192;
const HISTORY: usize = 100;

#[derive(Clone, Default, PartialEq)]
struct State {
    text: String,
    anchor: usize,
    caret: usize,
}

/// Any of these can be a password.
impl Drop for State {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} bytes, {}..{}",
            self.text.len(),
            self.anchor,
            self.caret
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preedit {
    pub text: String,
    /// Caret inside the composition.
    pub caret: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Run {
    #[default]
    None,
    Typing,
    Erasing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Character,
    Word,
    Line,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ignored,
    /// Only the caret or selection moved.
    Moved,
    Changed,
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    now: State,
    preedit: Option<Preedit>,
    /// Everything after this offset was proposed, not typed.
    typed: Option<usize>,
    undo: Vec<State>,
    redo: Vec<State>,
    run: Run,
    /// Shows and hands out no characters, for passwords.
    hidden: bool,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.now.text
    }

    /// The text without a proposed completion.
    pub fn typed(&self) -> &str {
        &self.now.text[..self.typed.unwrap_or(self.now.text.len())]
    }

    pub fn caret(&self) -> usize {
        self.now.caret
    }

    pub fn anchor(&self) -> usize {
        self.now.anchor
    }

    pub fn selection(&self) -> Range<usize> {
        self.now.caret.min(self.now.anchor)..self.now.caret.max(self.now.anchor)
    }

    pub fn selected(&self) -> &str {
        if self.hidden {
            return "";
        }
        &self.now.text[self.selection()]
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// Replaces everything without leaving a trace in the undo history.
    pub fn set(&mut self, text: &str) {
        let text = clean(text);
        let end = floor(&text, LIMIT);
        let mut kept = String::with_capacity(if self.hidden { LIMIT } else { end });
        kept.push_str(&text[..end]);
        *self = Self {
            now: State {
                text: kept,
                anchor: end,
                caret: end,
            },
            hidden: self.hidden,
            ..Default::default()
        };
    }

    /// For passwords: the text is not shown, copied or read out, and cannot come back by
    /// undoing. It has all the room it may need, since growing would leave copies behind.
    pub fn hide(&mut self) {
        self.hidden = true;
        let before = std::mem::take(&mut self.now);
        self.set(&before.text);
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn select(&mut self, anchor: usize, caret: usize) {
        self.accept();
        self.now.anchor = floor(&self.now.text, anchor);
        self.now.caret = floor(&self.now.text, caret);
        self.run = Run::None;
    }

    pub fn select_all(&mut self) {
        self.select(0, self.now.text.len());
    }

    /// Selects the word or everything around a position, for multiple clicks.
    pub fn select_unit(&mut self, at: usize, unit: Unit) {
        let range = self.unit(at, unit);
        self.select(range.start, range.end);
    }

    /// Extends a selection that started with `origin` so both units stay covered.
    pub fn extend(&mut self, origin: Range<usize>, at: usize, unit: Unit) {
        let to = self.unit(at, unit);
        if to.start < origin.start {
            self.select(origin.end, to.start);
        } else {
            self.select(origin.start, to.end.max(origin.end));
        }
    }

    pub fn unit(&self, at: usize, unit: Unit) -> Range<usize> {
        let text = &self.now.text;
        let at = floor(text, at);
        match unit {
            Unit::Character => at..at,
            Unit::Line => 0..text.len(),
            Unit::Word => {
                let Some(class) = text[at..]
                    .chars()
                    .next()
                    .or_else(|| text[..at].chars().next_back())
                    .map(class)
                else {
                    return at..at;
                };
                let start = text[..at]
                    .char_indices()
                    .rev()
                    .take_while(|(_, c)| self::class(*c) == class)
                    .last()
                    .map_or(at, |(i, _)| i);
                let end = text[at..]
                    .find(|c| self::class(c) != class)
                    .map_or(text.len(), |i| at + i);
                start..end
            }
        }
    }

    /// A proposed ending is part of the text as soon as the user does anything with it.
    fn accept(&mut self) {
        self.typed = None;
    }

    fn checkpoint(&mut self, run: Run) {
        if self.hidden {
            return;
        }
        if self.run != run || run == Run::None {
            self.undo.push(self.now.clone());
            if self.undo.len() > HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.run = run;
    }

    fn replace(&mut self, range: Range<usize>, with: &str) {
        self.now.text.replace_range(range.clone(), with);
        self.now.caret = range.start + with.len();
        self.now.anchor = self.now.caret;
    }

    pub fn insert(&mut self, text: &str) -> Outcome {
        let text = clean(text);
        self.preedit = None;
        if text.is_empty() {
            return Outcome::Ignored;
        }
        let range = self.selection();
        let room = LIMIT - (self.now.text.len() - range.len());
        let text = &text[..floor(&text, room)];
        // One undo step per word, and per paste.
        let single = text.chars().take(2).count() == 1;
        let word = single && !text.starts_with(char::is_whitespace) && range.is_empty();
        if !single {
            self.run = Run::None;
        }
        if let Some(end) = self.typed.take() {
            // The proposal was never the user's text, so undo must not bring it back.
            let mut before = self.now.clone();
            before.text.truncate(end);
            before.anchor = end;
            before.caret = end;
            if self.run != Run::Typing {
                self.undo.push(before);
            }
            self.redo.clear();
            self.run = Run::Typing;
        } else {
            self.checkpoint(if single { Run::Typing } else { Run::None });
        }
        self.replace(range, text);
        if single && !word {
            self.run = Run::None;
        }
        Outcome::Changed
    }

    fn erase(&mut self, range: Range<usize>, run: Run) -> Outcome {
        if range.is_empty() {
            return Outcome::Ignored;
        }
        if let Some(end) = self.typed.take()
            && range == (end..self.now.text.len())
        {
            self.replace(range, "");
            return Outcome::Changed;
        }
        self.checkpoint(run);
        self.replace(range, "");
        Outcome::Changed
    }

    pub fn delete(&mut self, back: bool, unit: Unit) -> Outcome {
        self.preedit = None;
        let selection = self.selection();
        if !selection.is_empty() {
            return self.erase(selection, Run::None);
        }
        let to = self.step(self.now.caret, back, unit);
        let range = to.min(self.now.caret)..to.max(self.now.caret);
        self.erase(
            range,
            if unit == Unit::Character {
                Run::Erasing
            } else {
                Run::None
            },
        )
    }

    pub fn cut(&mut self) -> Outcome {
        self.erase(self.selection(), Run::None)
    }

    pub fn travel(&mut self, back: bool, unit: Unit, extend: bool) -> Outcome {
        let selection = self.selection();
        let to = if !extend && !selection.is_empty() && unit == Unit::Character {
            if back { selection.start } else { selection.end }
        } else {
            self.step(self.now.caret, back, unit)
        };
        let anchor = if extend { self.now.anchor } else { to };
        self.select(anchor, to);
        Outcome::Moved
    }

    fn step(&self, from: usize, back: bool, unit: Unit) -> usize {
        let text = &self.now.text;
        match unit {
            Unit::Line => {
                if back {
                    0
                } else {
                    text.len()
                }
            }
            Unit::Character => {
                let mut cursor = GraphemeCursor::new(from, text.len(), true);
                let next = if back {
                    cursor.prev_boundary(text, 0)
                } else {
                    cursor.next_boundary(text, 0)
                };
                next.ok().flatten().unwrap_or(from)
            }
            Unit::Word if back => {
                let end = text[..from].trim_end().len();
                let word = text[..end].chars().next_back().map(class);
                text[..end]
                    .char_indices()
                    .rev()
                    .take_while(|(_, c)| Some(class(*c)) == word)
                    .last()
                    .map_or(0, |(i, _)| i)
            }
            Unit::Word => {
                let rest = &text[from..];
                let word = rest.chars().next().map(class);
                let run = rest.find(|c| Some(class(c)) != word).unwrap_or(rest.len());
                from + run + (rest[run..].len() - rest[run..].trim_start().len())
            }
        }
    }

    pub fn undo(&mut self) -> Outcome {
        self.accept();
        let Some(state) = self.undo.pop() else {
            return Outcome::Ignored;
        };
        self.redo.push(std::mem::replace(&mut self.now, state));
        self.run = Run::None;
        Outcome::Changed
    }

    pub fn redo(&mut self) -> Outcome {
        self.accept();
        let Some(state) = self.redo.pop() else {
            return Outcome::Ignored;
        };
        self.undo.push(std::mem::replace(&mut self.now, state));
        self.run = Run::None;
        Outcome::Changed
    }

    /// Shows an ending behind the caret, selected so further typing replaces it.
    pub fn propose(&mut self, ending: &str) {
        let end = self.typed().len();
        if self.now.text[..end].len() + ending.len() > LIMIT {
            return;
        }
        self.now.text.truncate(end);
        self.now.text.push_str(ending);
        self.now.caret = end;
        self.now.anchor = self.now.text.len();
        self.typed = (!ending.is_empty()).then_some(end);
    }

    pub fn compose(&mut self, preedit: Option<Preedit>) {
        if preedit.is_some() && self.preedit.is_none() {
            // The composition takes the place of the selection.
            let selection = self.selection();
            self.erase(selection, Run::None);
        }
        self.preedit = preedit.filter(|p| !p.text.is_empty());
    }

    /// Text as shown, with the composition in place, its range and the visible caret.
    pub fn shown(&self) -> (std::borrow::Cow<'_, str>, Range<usize>, usize) {
        let (text, preedit, caret) = self.composed();
        if self.hidden {
            return (text.chars().map(mark).collect(), preedit, caret);
        }
        (text, preedit, caret)
    }

    fn composed(&self) -> (std::borrow::Cow<'_, str>, Range<usize>, usize) {
        let caret = self.now.caret;
        match &self.preedit {
            None => (self.now.text.as_str().into(), caret..caret, caret),
            Some(p) => {
                let mut text = self.now.text.clone();
                text.insert_str(caret, &p.text);
                (
                    text.into(),
                    caret..caret + p.text.len(),
                    caret + floor(&p.text, p.caret),
                )
            }
        }
    }
}

/// Stands for a hidden character of the same length, so that positions stay the same.
fn mark(c: char) -> char {
    match c.len_utf8() {
        1 => '*',
        2 => '\u{b7}',
        3 => '\u{2022}',
        _ => '\u{1f784}',
    }
}

/// Words stop at punctuation so Ctrl+Backspace removes one part of an address.
fn class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// Nearest grapheme boundary at or before `at`.
fn floor(text: &str, at: usize) -> usize {
    if at >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .take_while(|&i| i <= at)
        .last()
        .unwrap_or(0)
}

/// Line breaks become spaces inside text and vanish at its ends. Control characters and
/// invisible direction overrides that could disguise an address are dropped.
fn clean(text: &str) -> Zeroizing<String> {
    // Nothing gets longer, so the text never moves while it is collected.
    let mut out = Zeroizing::new(String::with_capacity(text.len()));
    out.extend(
        text.trim_matches(['\r', '\n'])
            .chars()
            .filter_map(|c| match c {
                '\r' => None,
                '\n' | '\t' => Some(' '),
                '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
                c if c.is_control() => None,
                c => Some(c),
            }),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        let mut e = Editor::default();
        e.set(text);
        e
    }

    fn type_text(e: &mut Editor, text: &str) {
        for c in text.chars() {
            e.insert(c.encode_utf8(&mut [0; 4]));
        }
    }

    #[test]
    fn typing_replaces_the_selection_and_undo_restores_words() {
        let mut e = Editor::default();
        type_text(&mut e, "steel browser");
        assert_eq!(e.text(), "steel browser");
        e.undo();
        assert_eq!(e.text(), "steel ");
        e.undo();
        e.undo();
        assert_eq!(e.text(), "");
        assert_eq!(e.undo(), Outcome::Ignored);
        while e.redo() == Outcome::Changed {}
        assert_eq!(e.text(), "steel browser");
        e.select_all();
        e.insert("x");
        assert_eq!((e.text(), e.caret()), ("x", 1));
        e.undo();
        assert_eq!((e.text(), e.selected()), ("steel browser", "steel browser"));
    }

    #[test]
    fn moves_and_deletes_whole_graphemes() {
        let family = "👨‍👩‍👧";
        let mut e = editor(&format!("a{family}e\u{301}"));
        e.travel(true, Unit::Character, false);
        assert_eq!(e.caret(), 1 + family.len());
        e.delete(true, Unit::Character);
        assert_eq!(e.text(), "ae\u{301}");
        e.delete(false, Unit::Character);
        assert_eq!(e.text(), "a");
    }

    #[test]
    fn words_follow_the_parts_of_an_address() {
        let mut e = editor("https://news.example.com/world today");
        let stops: Vec<_> = std::iter::from_fn(|| {
            (e.caret() > 0).then(|| {
                e.travel(true, Unit::Word, false);
                e.text()[e.caret()..].to_owned()
            })
        })
        .collect();
        assert_eq!(stops[..3], ["today", "world today", "/world today"]);
        assert_eq!(
            stops.last().unwrap(),
            "https://news.example.com/world today"
        );
        e.travel(false, Unit::Word, false);
        assert_eq!(e.caret(), 5);
        e.select_unit(10, Unit::Word);
        assert_eq!(e.selected(), "news");
        e.select_unit(e.text().len(), Unit::Word);
        assert_eq!(e.selected(), "today");
        e.delete(true, Unit::Word);
        e.delete(true, Unit::Word);
        assert_eq!(e.text(), "https://news.example.com/");
    }

    #[test]
    fn arrows_collapse_a_selection_to_its_edge() {
        let mut e = editor("abcdef");
        e.select(1, 4);
        e.travel(true, Unit::Character, false);
        assert_eq!((e.anchor(), e.caret()), (1, 1));
        e.select(1, 4);
        e.travel(false, Unit::Character, false);
        assert_eq!(e.caret(), 4);
        e.travel(true, Unit::Character, true);
        assert_eq!(e.selected(), "d");
    }

    #[test]
    fn drag_selection_keeps_the_first_word() {
        let mut e = editor("one two three");
        let origin = e.unit(5, Unit::Word);
        e.extend(origin.clone(), 9, Unit::Word);
        assert_eq!(e.selected(), "two three");
        e.extend(origin, 1, Unit::Word);
        assert_eq!(e.selected(), "one two");
    }

    #[test]
    fn proposals_never_count_as_typed_text() {
        let mut e = Editor::default();
        type_text(&mut e, "ex");
        e.propose("ample.com");
        assert_eq!(
            (e.text(), e.typed(), e.selected()),
            ("example.com", "ex", "ample.com")
        );
        type_text(&mut e, "a");
        assert_eq!((e.text(), e.typed()), ("exa", "exa"));
        e.propose("mple.com");
        e.delete(true, Unit::Character);
        assert_eq!((e.text(), e.typed()), ("exa", "exa"));
        e.propose("mple.com");
        e.travel(false, Unit::Line, false);
        assert_eq!(e.typed(), "example.com", "moving accepts the proposal");
        e.undo();
        assert_eq!(e.text(), "");
    }

    #[test]
    fn pasted_text_is_flattened_and_bounded() {
        let mut e = Editor::default();
        e.insert("\nhttps://a.example/\r\nnext\u{202e}\u{7}\n");
        assert_eq!(e.text(), "https://a.example/ next");
        e.insert(&"é".repeat(LIMIT));
        assert!(e.text().len() <= LIMIT);
        assert_eq!(e.insert("x"), Outcome::Changed);
        assert!(e.text().len() <= LIMIT);
    }

    #[test]
    fn a_password_leaves_no_trace_in_the_field() {
        let mut e = Editor::default();
        e.hide();
        let room = e.now.text.as_ptr();
        type_text(&mut e, "synthetic");
        e.delete(true, Unit::Character);
        assert_eq!(e.text(), "syntheti");
        assert_eq!((e.undo(), e.redo()), (Outcome::Ignored, Outcome::Ignored));
        assert!(e.undo.is_empty() && e.redo.is_empty());
        e.insert(&"x".repeat(LIMIT));
        assert_eq!(e.now.text.as_ptr(), room, "the text was moved");
        e.select_all();
        assert_eq!(e.selected(), "");
        assert!(e.shown().0.chars().all(|c| c == '*'));
        e.set("synthetic");
        assert!(!format!("{e:?}").contains("synth"));
        assert!(e.now.text.capacity() >= LIMIT);
    }

    #[test]
    fn composition_replaces_the_selection_and_is_not_text_until_committed() {
        let mut e = editor("ab");
        e.select(1, 2);
        e.compose(Some(Preedit {
            text: "にほ".into(),
            caret: 6,
        }));
        let (shown, range, caret) = e.shown();
        assert_eq!((shown.as_ref(), range, caret), ("aにほ", 1..7, 7));
        assert_eq!(e.text(), "a");
        e.compose(None);
        assert_eq!(e.shown().0, "a");
        e.insert("日本");
        assert_eq!(e.text(), "a日本");
    }
}
