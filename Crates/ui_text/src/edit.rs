//! Single-line/multi-line text editing model.

pub use ignit_ui::UiClipboard;

use ignit_ui::{UiKey, UiModifiers};

use crate::shape::ShapedText;

/// Desktop clipboard backed by `arboard`. Construction may fail without a
/// display; the editor still works with copy/cut/paste as no-ops.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl SystemClipboard {
    /// Opens the desktop system clipboard.
    ///
    /// Opening may fail on headless systems; in that case the clipboard keeps
    /// working as a no-op.
    ///
    /// ```no_run
    /// use ignit_ui_text::SystemClipboard;
    ///
    /// let clipboard = SystemClipboard::new();
    /// ```
    pub fn new() -> Self {
        Self {
            inner: arboard::Clipboard::new().ok(),
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Default for SystemClipboard {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl UiClipboard for SystemClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.inner.as_mut()?.get_text().ok()
    }

    fn set_text(&mut self, text: String) {
        if let Some(clipboard) = self.inner.as_mut() {
            let _ = clipboard.set_text(text);
        }
    }
}

/// Mobile clipboard fallback. `arboard` has no Android or iOS backend, so the
/// editor uses a process-local buffer until a native clipboard integration is
/// added.
#[cfg(any(target_os = "android", target_os = "ios"))]
#[derive(Default)]
pub struct SystemClipboard {
    inner: ignit_ui::UiMemoryClipboard,
}

#[cfg(any(target_os = "android", target_os = "ios"))]
impl SystemClipboard {
    /// Creates the process-local mobile clipboard fallback.
    pub fn new() -> Self {
        Self::default()
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
impl UiClipboard for SystemClipboard {
    fn get_text(&mut self) -> Option<String> {
        self.inner.get_text()
    }

    fn set_text(&mut self, text: String) {
        self.inner.set_text(text);
    }
}

/// Display-independent state for editing a single- or multi-line text buffer.
///
/// `cursor` and `anchor` are UTF-8 byte offsets into [`text`](Self::text). A
/// selection exists whenever the two differ, with `anchor` marking the fixed
/// end and `cursor` the moving end. All movement and deletion operations
/// preserve character boundaries.
///
/// ```
/// use ignit_ui_text::TextEditState;
///
/// let mut edit = TextEditState::new("hello");
/// edit.backspace();
/// edit.insert_text("!");
/// assert_eq!(edit.text, "hell!");
///
/// edit.home(false);
/// edit.move_right(true);
/// edit.move_right(true);
/// assert_eq!(edit.selected_text(), "he");
/// ```
#[derive(Clone, Debug, Default)]
pub struct TextEditState {
    /// Current text buffer.
    pub text: String,
    /// Cursor position as a byte offset into [`text`](Self::text).
    pub cursor: usize,
    /// Selection anchor as a byte offset into [`text`](Self::text). Equal to
    /// `cursor` when nothing is selected.
    pub anchor: usize,
    /// Horizontal scroll offset in shaped-text units, reset when the text is
    /// replaced.
    pub scroll_x: f32,
    /// Whether the field accepts multi-line content and uses a wider caret.
    pub multiline: bool,
    /// Maximum content width in logical pixels, or `0.0` when unconstrained.
    pub max_width: f32,
}

impl TextEditState {
    /// Creates edit state for `text` with the cursor and anchor at the end and
    /// any horizontal scroll cleared.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            anchor: cursor,
            scroll_x: 0.0,
            multiline: false,
            max_width: 0.0,
        }
    }

    /// Replaces the buffer, moves the cursor and anchor to the end, and resets
    /// horizontal scrolling.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.anchor = self.cursor;
        self.scroll_x = 0.0;
    }

    /// Returns the selected byte range as `(start, end)` with `start <= end`,
    /// or `None` when the selection is empty.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        (self.cursor != self.anchor)
            .then_some((self.cursor.min(self.anchor), self.cursor.max(self.anchor)))
    }

    /// Returns the currently selected text, or an empty string without a
    /// selection.
    pub fn selected_text(&self) -> &str {
        self.selection_range()
            .map(|(start, end)| &self.text[start..end])
            .unwrap_or("")
    }

    /// Replaces any selection with `value` at the cursor and leaves the cursor
    /// and anchor after the inserted text.
    pub fn insert_text(&mut self, value: &str) {
        self.delete_selection();
        self.text.insert_str(self.cursor, value);
        self.cursor += value.len();
        self.anchor = self.cursor;
    }

    /// Inserts typed text through [`insert_text`](Self::insert_text), ignoring
    /// empty input.
    pub fn apply_text_input(&mut self, value: &str) {
        if !value.is_empty() {
            self.insert_text(value);
        }
    }

    /// Deletes the selection if there is one, otherwise removes the character
    /// immediately before the cursor.
    pub fn backspace(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        let start = self.prev_boundary(self.cursor);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
        self.anchor = start;
    }

    /// Deletes the selection if there is one, otherwise removes the character
    /// immediately after the cursor.
    pub fn delete(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        let end = self.next_boundary(self.cursor);
        self.text.replace_range(self.cursor..end, "");
        self.anchor = self.cursor;
    }

    /// Removes the selected range and collapses the cursor and anchor at its
    /// start. Does nothing when there is no selection.
    pub fn delete_selection(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = start;
        }
    }

    /// Moves the cursor one character to the left. When `select` is `true` the
    /// anchor stays fixed so the selection grows or shrinks; otherwise the
    /// selection collapses.
    pub fn move_left(&mut self, select: bool) {
        let next = self.prev_boundary(self.cursor);
        self.move_to(next, select);
    }

    /// Moves the cursor one character to the right. When `select` is `true` the
    /// anchor stays fixed so the selection grows or shrinks; otherwise the
    /// selection collapses.
    pub fn move_right(&mut self, select: bool) {
        let next = self.next_boundary(self.cursor);
        self.move_to(next, select);
    }

    /// Moves the cursor to the start of the previous word, skipping whitespace
    /// first. Selection behavior matches [`move_left`](Self::move_left).
    pub fn move_word_left(&mut self, select: bool) {
        let mut index = self.cursor;
        while index > 0 {
            let prev = self.prev_boundary(index);
            if self.text[prev..index].chars().all(char::is_whitespace) {
                index = prev;
            } else {
                break;
            }
        }
        while index > 0 {
            let prev = self.prev_boundary(index);
            if self.text[prev..index].chars().all(char::is_whitespace) {
                break;
            }
            index = prev;
        }
        self.move_to(index, select);
    }

    /// Moves the cursor past the next word, skipping whitespace first.
    /// Selection behavior matches [`move_right`](Self::move_right).
    pub fn move_word_right(&mut self, select: bool) {
        let mut index = self.cursor;
        while index < self.text.len() {
            let next = self.next_boundary(index);
            if self.text[index..next].chars().all(char::is_whitespace) {
                index = next;
            } else {
                break;
            }
        }
        while index < self.text.len() {
            let next = self.next_boundary(index);
            if self.text[index..next].chars().all(char::is_whitespace) {
                break;
            }
            index = next;
        }
        self.move_to(index, select);
    }

    /// Moves the cursor to the start of the current line. When `select` is
    /// `true` the selection extends to that position.
    pub fn home(&mut self, select: bool) {
        let start = self.text[..self.cursor]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        self.move_to(start, select);
    }

    /// Moves the cursor to the end of the current line. When `select` is `true`
    /// the selection extends to that position.
    pub fn end(&mut self, select: bool) {
        let end = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |index| self.cursor + index);
        self.move_to(end, select);
    }

    /// Selects the entire buffer, placing the anchor at the start and the
    /// cursor at the end.
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// Writes the selected text to `clipboard`. Does nothing when there is no
    /// selection.
    ///
    /// ```
    /// use ignit_ui::UiMemoryClipboard;
    /// use ignit_ui_text::{TextEditState, UiClipboard};
    ///
    /// let mut clipboard = UiMemoryClipboard::default();
    /// let mut edit = TextEditState::new("copy me");
    /// edit.select_all();
    /// edit.copy(&mut clipboard);
    /// assert_eq!(clipboard.get_text().as_deref(), Some("copy me"));
    /// ```
    pub fn copy(&mut self, clipboard: &mut dyn UiClipboard) {
        if let Some((start, end)) = self.selection_range() {
            clipboard.set_text(self.text[start..end].to_string());
        }
    }

    /// Writes the selected text to `clipboard` and deletes the selection.
    /// Does nothing when there is no selection.
    pub fn cut(&mut self, clipboard: &mut dyn UiClipboard) {
        if let Some((start, end)) = self.selection_range() {
            clipboard.set_text(self.text[start..end].to_string());
            self.delete_selection();
        }
    }

    /// Replaces any selection with the clipboard's current text. Does nothing
    /// when the clipboard has no text.
    pub fn paste(&mut self, clipboard: &mut dyn UiClipboard) {
        if let Some(text) = clipboard.get_text() {
            self.insert_text(&text);
        }
    }

    /// Applies a keyboard event to the edit state.
    ///
    /// Returns `true` when Enter should submit the field; the caller decides
    /// what submission means. Unhandled keys are ignored.
    ///
    /// ```
    /// use ignit_ui::{UiKey, UiModifiers};
    /// use ignit_ui_text::TextEditState;
    ///
    /// let mut edit = TextEditState::new("");
    /// let modifiers = UiModifiers::default();
    /// assert!(!edit.handle_key(UiKey::Character('a'), modifiers));
    /// assert_eq!(edit.text, "a");
    /// assert!(edit.handle_key(UiKey::Enter, modifiers));
    /// ```
    pub fn handle_key(&mut self, key: UiKey, modifiers: UiModifiers) -> bool {
        let select = modifiers.shift;
        match key {
            UiKey::Character(character) if !modifiers.ctrl && !modifiers.super_key => {
                let mut buffer = [0u8; 4];
                self.apply_text_input(character.encode_utf8(&mut buffer));
            }
            UiKey::Space if !modifiers.ctrl && !modifiers.super_key => {
                self.apply_text_input(" ");
            }
            UiKey::Backspace => self.backspace(),
            UiKey::Delete => self.delete(),
            UiKey::ArrowLeft if modifiers.ctrl => self.move_word_left(select),
            UiKey::ArrowRight if modifiers.ctrl => self.move_word_right(select),
            UiKey::ArrowLeft => self.move_left(select),
            UiKey::ArrowRight => self.move_right(select),
            UiKey::Home => self.home(select),
            UiKey::End => self.end(select),
            UiKey::Enter => return true,
            UiKey::Escape | UiKey::Tab => {}
            UiKey::ArrowUp | UiKey::ArrowDown | UiKey::PageUp | UiKey::PageDown => {}
            UiKey::Character(_) | UiKey::Space | UiKey::Function(_) | UiKey::Backquote => {}
        }
        false
    }

    /// Hit-tests the point `(x, y)` against `shaped` and moves the cursor
    /// there, collapsing the selection.
    pub fn set_cursor_from_hit(
        &mut self,
        shaped: &ShapedText,
        engine: &mut crate::TextEngine,
        x: f32,
        y: f32,
    ) {
        self.cursor = engine.hit_to_cursor(shaped, x, y);
        self.anchor = self.cursor;
    }

    /// Returns the caret rectangle `[x, y, width, height]` in shaped-text
    /// coordinates for this state's cursor, taking the line height and
    /// [`multiline`](Self::multiline) width into account. Returns `None` only
    /// when the cursor cannot be positioned.
    pub fn cursor_rect(
        &self,
        shaped: &ShapedText,
        engine: &mut crate::TextEngine,
    ) -> Option<[f32; 4]> {
        let (x, y) = engine.cursor_position(shaped, self.cursor)?;
        let height = shaped
            .lines
            .iter()
            .find(|line| self.cursor >= line.start && self.cursor <= line.end)
            .map_or(16.0, |line| line.height);
        Some([x, y, if self.multiline { 2.0 } else { 1.5 }, height])
    }

    fn move_to(&mut self, index: usize, select: bool) {
        self.cursor = index;
        if !select {
            self.anchor = index;
        }
    }

    fn prev_boundary(&self, index: usize) -> usize {
        self.text[..index]
            .char_indices()
            .next_back()
            .map_or(0, |(offset, _)| offset)
    }

    fn next_boundary(&self, index: usize) -> usize {
        self.text[index..]
            .char_indices()
            .nth(1)
            .map_or(self.text.len(), |(offset, _)| index + offset)
    }
}
