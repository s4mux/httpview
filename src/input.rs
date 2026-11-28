//! Text entry: a single-line field and a small multi-line editor.
//!
//! Both index by character rather than byte, so a URL with non-ASCII in it
//! cannot be cut in half.

/// A one-line field with a cursor, used for the URL and for table cells.
#[derive(Debug, Clone, Default)]
pub struct Input {
    chars: Vec<char>,
    cursor: usize,
}

impl Input {
    pub fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let cursor = chars.len();
        Input { chars, cursor }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    /// Pasting: newlines are dropped, since this is a single-line field.
    pub fn insert_str(&mut self, text: &str) {
        for c in text.chars().filter(|c| *c != '\n' && *c != '\r') {
            self.insert(c);
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    /// Ctrl-W: deletes the word before the cursor.
    pub fn delete_word_back(&mut self) {
        // Skip separators directly behind the cursor, then the word itself.
        while self.cursor > 0 && is_separator(self.chars[self.cursor - 1]) {
            self.backspace();
        }
        while self.cursor > 0 && !is_separator(self.chars[self.cursor - 1]) {
            self.backspace();
        }
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        if self.cursor < self.chars.len() {
            self.cursor += 1;
        }
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    /// The slice that fits in `width` columns, and the cursor's column in it.
    ///
    /// The window follows the cursor, so a long URL scrolls rather than being
    /// cut off at the pane edge.
    pub fn view(&self, width: usize) -> (String, usize) {
        if width == 0 {
            return (String::new(), 0);
        }
        // Leave a column for the cursor sitting past the last character.
        let span = width.saturating_sub(1).max(1);
        let start = self.cursor.saturating_sub(span);
        let end = (start + width).min(self.chars.len());
        let text: String = self.chars[start..end].iter().collect();
        (text, self.cursor - start)
    }
}

fn is_separator(c: char) -> bool {
    !c.is_alphanumeric() && c != '_' && c != '%'
}

/// A modest multi-line editor, enough for a JSON body.
#[derive(Debug, Clone)]
pub struct TextArea {
    lines: Vec<String>,
    row: usize,
    /// Character index within the current line.
    col: usize,
}

impl Default for TextArea {
    fn default() -> Self {
        TextArea {
            lines: vec![String::new()],
            row: 0,
            col: 0,
        }
    }
}

impl TextArea {
    pub fn new(text: &str) -> Self {
        let lines: Vec<String> = if text.is_empty() {
            vec![String::new()]
        } else {
            text.lines().map(str::to_string).collect()
        };
        let lines = if lines.is_empty() {
            vec![String::new()]
        } else {
            lines
        };
        TextArea {
            row: lines.len() - 1,
            col: lines[lines.len() - 1].chars().count(),
            lines,
        }
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    pub fn cursor(&self) -> (usize, usize) {
        (self.row, self.col)
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty()
    }

    fn current_len(&self) -> usize {
        self.lines[self.row].chars().count()
    }

    fn replace_line(&mut self, row: usize, chars: Vec<char>) {
        self.lines[row] = chars.into_iter().collect();
    }

    pub fn insert(&mut self, c: char) {
        let mut chars: Vec<char> = self.lines[self.row].chars().collect();
        chars.insert(self.col.min(chars.len()), c);
        self.replace_line(self.row, chars);
        self.col += 1;
    }

    pub fn newline(&mut self) {
        let chars: Vec<char> = self.lines[self.row].chars().collect();
        let split = self.col.min(chars.len());
        let tail: String = chars[split..].iter().collect();
        self.replace_line(self.row, chars[..split].to_vec());
        self.lines.insert(self.row + 1, tail);
        self.row += 1;
        self.col = 0;
    }

    pub fn insert_str(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.newline(),
                '\r' => {}
                c => self.insert(c),
            }
        }
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            let mut chars: Vec<char> = self.lines[self.row].chars().collect();
            chars.remove(self.col - 1);
            self.replace_line(self.row, chars);
            self.col -= 1;
        } else if self.row > 0 {
            // Join this line onto the end of the previous one.
            let current = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.current_len();
            self.lines[self.row].push_str(&current);
        }
    }

    pub fn delete(&mut self) {
        if self.col < self.current_len() {
            let mut chars: Vec<char> = self.lines[self.row].chars().collect();
            chars.remove(self.col);
            self.replace_line(self.row, chars);
        } else if self.row + 1 < self.lines.len() {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next);
        }
    }

    pub fn left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.current_len();
        }
    }

    pub fn right(&mut self) {
        if self.col < self.current_len() {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    pub fn up(&mut self) {
        if self.row > 0 {
            self.row -= 1;
            self.col = self.col.min(self.current_len());
        }
    }

    pub fn down(&mut self) {
        if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = self.col.min(self.current_len());
        }
    }

    pub fn home(&mut self) {
        self.col = 0;
    }

    pub fn end(&mut self) {
        self.col = self.current_len();
    }

    /// Replaces the whole content, putting the cursor at the start.
    pub fn set(&mut self, text: &str) {
        *self = TextArea::new(text);
        self.row = 0;
        self.col = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_deleting_in_a_field() {
        let mut input = Input::new("");
        input.insert_str("https://x");
        assert_eq!(input.text(), "https://x");
        assert_eq!(input.cursor(), 9);
        input.backspace();
        assert_eq!(input.text(), "https://");
        assert_eq!(input.cursor(), 8);
    }

    #[test]
    fn the_cursor_moves_without_falling_off_the_ends() {
        let mut input = Input::new("abc");
        input.right();
        assert_eq!(input.cursor(), 3, "already at the end");
        input.home();
        input.left();
        assert_eq!(input.cursor(), 0, "already at the start");
        input.end();
        assert_eq!(input.cursor(), 3);
    }

    #[test]
    fn inserting_happens_at_the_cursor_not_the_end() {
        let mut input = Input::new("ac");
        input.left();
        input.insert('b');
        assert_eq!(input.text(), "abc");
    }

    #[test]
    fn delete_removes_forwards() {
        let mut input = Input::new("abc");
        input.home();
        input.delete();
        assert_eq!(input.text(), "bc");
        input.end();
        input.delete();
        assert_eq!(input.text(), "bc", "nothing to delete past the end");
    }

    #[test]
    fn a_field_holds_no_newlines_even_when_pasted() {
        let mut input = Input::new("");
        input.insert_str("one\ntwo\r\nthree");
        assert_eq!(input.text(), "onetwothree");
    }

    #[test]
    fn non_ascii_is_handled_by_character_not_byte() {
        let mut input = Input::new("grüße");
        input.backspace();
        assert_eq!(input.text(), "grüß");
        input.home();
        input.delete();
        assert_eq!(input.text(), "rüß");
    }

    #[test]
    fn ctrl_w_deletes_the_last_path_segment() {
        let mut input = Input::new("https://api.example.com/v1/users");
        input.delete_word_back();
        assert_eq!(input.text(), "https://api.example.com/v1/");
        input.delete_word_back();
        assert_eq!(input.text(), "https://api.example.com/");
    }

    #[test]
    fn the_window_follows_the_cursor_on_a_long_value() {
        let mut input = Input::new("0123456789");
        let (text, column) = input.view(5);
        assert_eq!(text, "6789");
        assert_eq!(column, 4, "the cursor sits past the last character");
        input.home();
        let (text, column) = input.view(5);
        assert_eq!(text, "01234");
        assert_eq!(column, 0);
    }

    #[test]
    fn a_zero_width_view_is_empty_rather_than_a_panic() {
        assert_eq!(Input::new("abc").view(0), (String::new(), 0));
    }

    #[test]
    fn a_body_starts_as_one_empty_line() {
        let area = TextArea::default();
        assert!(area.is_empty());
        assert_eq!(area.lines(), &[String::new()]);
        assert_eq!(area.text(), "");
    }

    #[test]
    fn newlines_split_and_backspace_joins() {
        let mut area = TextArea::new("ab");
        area.left();
        area.newline();
        assert_eq!(area.lines(), &["a".to_string(), "b".to_string()]);
        assert_eq!(area.cursor(), (1, 0));
        area.backspace();
        assert_eq!(area.text(), "ab");
        assert_eq!(area.cursor(), (0, 1));
    }

    #[test]
    fn pasting_json_keeps_its_lines() {
        let mut area = TextArea::default();
        area.insert_str("{\n  \"a\": 1\n}");
        assert_eq!(area.lines().len(), 3);
        assert_eq!(area.text(), "{\n  \"a\": 1\n}");
        assert_eq!(area.cursor(), (2, 1));
    }

    #[test]
    fn moving_up_clamps_the_column_to_the_shorter_line() {
        let mut area = TextArea::new("ab\nlonger line");
        area.end();
        assert_eq!(area.cursor(), (1, 11));
        area.up();
        assert_eq!(
            area.cursor(),
            (0, 2),
            "clamped to the end of the short line"
        );
    }

    #[test]
    fn left_at_the_start_of_a_line_wraps_to_the_one_above() {
        let mut area = TextArea::new("ab\ncd");
        area.home();
        area.left();
        assert_eq!(area.cursor(), (0, 2));
    }

    #[test]
    fn delete_at_the_end_of_a_line_pulls_up_the_next() {
        let mut area = TextArea::new("ab\ncd");
        area.up();
        area.end();
        area.delete();
        assert_eq!(area.text(), "abcd");
    }

    #[test]
    fn setting_content_puts_the_cursor_at_the_start() {
        let mut area = TextArea::new("old");
        area.set("{\n}");
        assert_eq!(area.text(), "{\n}");
        assert_eq!(area.cursor(), (0, 0));
    }
}
