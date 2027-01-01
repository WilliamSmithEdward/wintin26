//! Scrollback screen buffer ported from `old-source/SCRBUF.CPP`.
//!
//! Stores lines in a bounded `VecDeque` ring buffer (up to 200,000 lines by default)
//! with both raw ANSI text and pre-parsed `StyledSpan` slices for O(visible) rendering.
//! Fixes original WinTin bugs including unsigned `Current < 0` underflow,
//! O(N) pointer-array shifting on purge, and broken ANSI `FormatAnsi` output.

use crate::ansi::{parse_ansi_spans, strip_ansi, ColorState, StyledSpan};
use crate::config::DEFAULT_BUFFER_SIZE;
use std::collections::VecDeque;

/// A single line stored in the terminal scrollback buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenLine {
    /// Raw line text including ANSI escape sequences (starting state carried across lines).
    pub raw: String,
    /// Pre-stripped plain text for fast selection, copy, and search.
    pub plain: String,
    /// Pre-parsed styled spans ready for zero-allocation GUI rendering.
    pub spans: Vec<StyledSpan>,
    /// Active color state at the beginning of this line.
    pub start_style: ColorState,
    /// Active color state at the end of this line.
    pub end_style: ColorState,
}

impl ScreenLine {
    fn from_raw(raw: String, start_style: ColorState) -> Self {
        if !raw.as_bytes().contains(&0x1b) {
            let spans = if raw.is_empty() {
                Vec::new()
            } else {
                vec![StyledSpan {
                    text: raw.clone(),
                    style: start_style,
                }]
            };
            let plain = raw.clone();
            return Self {
                raw,
                plain,
                spans,
                start_style,
                end_style: start_style,
            };
        }
        let mut cur = start_style;
        let mut prev = start_style;
        let spans = parse_ansi_spans(&raw, &mut cur, &mut prev);
        let plain = strip_ansi(&raw);
        Self {
            raw,
            plain,
            spans,
            start_style,
            end_style: cur,
        }
    }

    fn rebuild(&mut self) {
        if !self.raw.as_bytes().contains(&0x1b) {
            self.plain.clear();
            self.plain.push_str(&self.raw);
            self.spans.clear();
            if !self.raw.is_empty() {
                self.spans.push(StyledSpan {
                    text: self.raw.clone(),
                    style: self.start_style,
                });
            }
            self.end_style = self.start_style;
            return;
        }
        let mut cur = self.start_style;
        let mut prev = self.start_style;
        self.spans = parse_ansi_spans(&self.raw, &mut cur, &mut prev);
        self.plain = strip_ansi(&self.raw);
        self.end_style = cur;
    }
}

/// Position reference modes matching `SBSTART`, `SBEND`, `SBCURR` in `SCRBUF.H`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekOrigin {
    Start,
    End,
    Current,
}

/// Match location returned by scrollback search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: usize,
    pub col_start: usize,
    pub col_end: usize,
}

/// Bounded scrollback buffer for a single terminal window.
#[derive(Debug, Clone)]
pub struct ScreenBuffer {
    lines: VecDeque<ScreenLine>,
    max_lines: usize,
    current_line: usize,
    insert_line: usize,
    /// Byte offset inside `lines[insert_line].raw` for character insertion/backspace.
    insert_pos: usize,
    /// Monotonic revision counter incremented on any mutation.
    version: u64,
    /// Total number of lines purged from the front (useful for adjusting scroll/selection indices).
    purged_lines: u64,
    /// Active style carried forward to new lines.
    active_style: ColorState,
    /// Previous style before last highlight/SGR change (for `\x1b[99m`).
    prev_style: ColorState,
}

impl Default for ScreenBuffer {
    fn default() -> Self {
        Self::with_max_lines(DEFAULT_BUFFER_SIZE)
    }
}

impl ScreenBuffer {
    pub fn with_max_lines(max_lines: usize) -> Self {
        let max_lines = max_lines.max(1);
        let mut buf = Self {
            lines: VecDeque::with_capacity(max_lines.min(4096)),
            max_lines,
            current_line: 0,
            insert_line: 0,
            insert_pos: 0,
            version: 0,
            purged_lines: 0,
            active_style: ColorState::default(),
            prev_style: ColorState::default(),
        };
        buf.add_line("");
        buf
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn max_lines(&self) -> usize {
        self.max_lines
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn purged_lines(&self) -> u64 {
        self.purged_lines
    }

    pub fn current_line_index(&self) -> usize {
        self.current_line
    }

    pub fn insert_line_index(&self) -> usize {
        self.insert_line
    }

    pub fn insert_pos(&self) -> usize {
        self.insert_pos
    }

    pub fn get(&self, index: usize) -> Option<&ScreenLine> {
        self.lines.get(index)
    }

    pub fn current(&self) -> Option<&ScreenLine> {
        self.lines.get(self.current_line)
    }

    pub fn lines(&self) -> &VecDeque<ScreenLine> {
        &self.lines
    }

    pub fn set_max_lines(&mut self, max_lines: usize) {
        self.max_lines = max_lines.clamp(1, DEFAULT_BUFFER_SIZE);
        if self.lines.len() > self.max_lines {
            self.dispose_lines();
        }
    }

    pub fn clear(&mut self) {
        self.purged_lines += self.lines.len() as u64;
        self.lines.clear();
        self.current_line = 0;
        self.insert_line = 0;
        self.insert_pos = 0;
        self.active_style = ColorState::default();
        self.prev_style = ColorState::default();
        self.add_line("");
        self.version = self.version.wrapping_add(1);
    }

    pub fn set_current_line(&mut self, origin: SeekOrigin, offset: isize) -> bool {
        if self.lines.is_empty() {
            return false;
        }
        let target: isize = match origin {
            SeekOrigin::Start => offset,
            SeekOrigin::End => (self.lines.len() as isize - 1) + offset,
            SeekOrigin::Current => self.current_line as isize + offset,
        };
        if target < 0 {
            self.current_line = 0;
            true
        } else if (target as usize) >= self.lines.len() {
            self.current_line = self.lines.len() - 1;
            false
        } else {
            self.current_line = target as usize;
            true
        }
    }

    pub fn set_insert_pos(&mut self, origin: SeekOrigin, offset: isize) -> bool {
        let Some(line) = self.lines.get(self.insert_line) else {
            return false;
        };
        let char_len = line.raw.chars().count() as isize;
        let current_chars = line.raw[..self.insert_pos.min(line.raw.len())]
            .chars()
            .count() as isize;
        let target = match origin {
            SeekOrigin::Start => offset,
            SeekOrigin::End => char_len + offset,
            SeekOrigin::Current => current_chars + offset,
        };
        if target < 0 {
            self.insert_pos = 0;
            return false;
        }
        let clamped = (target as usize).min(char_len as usize);
        self.insert_pos = char_to_byte_index(&line.raw, clamped);
        target <= char_len
    }

    /// Append a new line carrying forward the active ANSI color state.
    pub fn add_line(&mut self, text: &str) {
        if self.lines.len() >= self.max_lines {
            self.dispose_lines();
        }
        let start_style = self
            .lines
            .back()
            .map(|l| l.end_style)
            .unwrap_or(self.active_style);
        let line = ScreenLine::from_raw(text.to_string(), start_style);
        self.active_style = line.end_style;
        self.insert_pos = line.raw.len();
        self.lines.push_back(line);
        self.current_line = self.lines.len() - 1;
        self.insert_line = self.current_line;
        self.version = self.version.wrapping_add(1);
    }

    /// Replace the current line's contents while preserving its starting color state.
    pub fn replace_current(&mut self, text: &str) -> bool {
        let Some(line) = self.lines.get_mut(self.current_line) else {
            return false;
        };
        line.raw.clear();
        line.raw.push_str(text);
        line.rebuild();
        self.insert_pos = line.raw.len();
        self.active_style = line.end_style;
        self.version = self.version.wrapping_add(1);
        true
    }

    /// Append a string stream (handling `\r`, `\n`, `\x08` backspace, and ANSI SGR codes).
    /// Returns the number of new lines added.
    pub fn append_str(&mut self, text: &str) -> usize {
        if text.is_empty() {
            return 0;
        }

        let mut added_lines = 0usize;
        let mut dirty_line = false;

        // Fast path: when there are no control characters (CR/LF/BS) and inserting at end,
        // append the entire chunk at once instead of per-character rebuilds.
        let at_end = self
            .lines
            .get(self.insert_line)
            .map(|l| self.insert_pos == l.raw.len())
            .unwrap_or(false);

        if at_end && !text.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0x08) {
            if let Some(line) = self.lines.get_mut(self.insert_line) {
                line.raw.push_str(text);
                self.insert_pos = line.raw.len();
                line.rebuild();
                self.active_style = line.end_style;
                self.version = self.version.wrapping_add(1);
            }
            return 0;
        }

        let mut chunk_start = 0usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;

        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if i > chunk_start {
                        self.insert_raw_slice(&text[chunk_start..i]);
                        dirty_line = true;
                    }
                    // Carriage return: ignore if paired with '\n', otherwise move insert_pos to 0.
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        // Let the next iteration handle '\n'.
                    } else if let Some(line) = self.lines.get(self.insert_line) {
                        // Skip any leading ANSI sequence if present, matching SCRBUF.CPP.
                        self.insert_pos = leading_ansi_len(&line.raw);
                    }
                    i += 1;
                    chunk_start = i;
                }
                b'\n' => {
                    if i > chunk_start {
                        self.insert_raw_slice(&text[chunk_start..i]);
                        dirty_line = true;
                    }
                    if dirty_line {
                        self.rebuild_insert_line();
                        dirty_line = false;
                    }
                    self.add_line("");
                    added_lines += 1;
                    i += 1;
                    chunk_start = i;
                }
                0x08 => {
                    if i > chunk_start {
                        self.insert_raw_slice(&text[chunk_start..i]);
                    }
                    self.backspace();
                    dirty_line = true;
                    i += 1;
                    chunk_start = i;
                }
                _ => {
                    // Safe for UTF-8: '\r', '\n', and 0x08 are ASCII (< 0x80) and never
                    // appear inside multi-byte UTF-8 continuation bytes (0x80..=0xBF).
                    i += 1;
                }
            }
        }

        if chunk_start < bytes.len() {
            self.insert_raw_slice(&text[chunk_start..]);
            dirty_line = true;
        }

        if dirty_line {
            self.rebuild_insert_line();
        }

        if added_lines > 0 || dirty_line {
            self.version = self.version.wrapping_add(1);
        }
        added_lines
    }

    pub fn insert_char(&mut self, c: char) -> usize {
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.append_str(s)
    }

    fn insert_raw_slice(&mut self, s: &str) {
        if let Some(line) = self.lines.get_mut(self.insert_line) {
            let pos = self.insert_pos.min(line.raw.len());
            if pos == line.raw.len() {
                line.raw.push_str(s);
            } else {
                line.raw.insert_str(pos, s);
            }
            self.insert_pos = pos + s.len();
        }
    }

    fn backspace(&mut self) {
        if let Some(line) = self.lines.get_mut(self.insert_line) {
            let pos = self.insert_pos.min(line.raw.len());
            if pos > 0 {
                if let Some((prev_idx, _)) = line.raw[..pos].char_indices().next_back() {
                    line.raw.replace_range(prev_idx..pos, "");
                    self.insert_pos = prev_idx;
                }
            }
        }
    }

    fn rebuild_insert_line(&mut self) {
        if let Some(line) = self.lines.get_mut(self.insert_line) {
            line.rebuild();
            self.active_style = line.end_style;
            self.prev_style = line.start_style;
        }
    }

    fn dispose_lines(&mut self) {
        let mut to_remove = (self.max_lines / 10).max(1);
        if self.lines.len() > self.max_lines {
            to_remove = to_remove.max(self.lines.len() - self.max_lines + 1);
        }
        if to_remove >= self.lines.len() {
            to_remove = self.lines.len().saturating_sub(1);
        }
        for _ in 0..to_remove {
            self.lines.pop_front();
        }
        self.purged_lines += to_remove as u64;
        self.current_line = self.current_line.saturating_sub(to_remove);
        self.insert_line = self.lines.len().saturating_sub(1);
        if let Some(line) = self.lines.get(self.insert_line) {
            self.insert_pos = self.insert_pos.min(line.raw.len());
        } else {
            self.insert_pos = 0;
        }
    }

    /// Extract plain text across an inclusive line range with character column bounds.
    pub fn extract_selection(
        &self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> String {
        if self.lines.is_empty() {
            return String::new();
        }
        let ((l1, c1), (l2, c2)) =
            if (start_line, start_col) <= (end_line, end_col) {
                ((start_line, start_col), (end_line, end_col))
            } else {
                ((end_line, end_col), (start_line, start_col))
            };
        let last_valid = self.lines.len() - 1;
        let l1 = l1.min(last_valid);
        let l2 = l2.min(last_valid);

        let cap: usize = (l1..=l2)
            .map(|r| self.lines[r].plain.len() + 2)
            .sum();
        let mut out = String::with_capacity(cap);
        for row in l1..=l2 {
            let plain = &self.lines[row].plain;
            let slice = if l1 == l2 {
                let s = char_to_byte_index(plain, c1);
                let e = char_to_byte_index(plain, c2);
                &plain[s..e]
            } else if row == l1 {
                let s = char_to_byte_index(plain, c1);
                &plain[s..]
            } else if row == l2 {
                let e = char_to_byte_index(plain, c2);
                &plain[..e]
            } else {
                plain.as_str()
            };
            out.push_str(slice);
            if row != l2 {
                out.push_str("\r\n");
            }
        }
        out
    }

    /// Search all lines in the buffer for `query`.
    pub fn search(&self, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let needle_chars = needle.chars().count();
        let mut results = Vec::new();

        let ascii_ci = !case_sensitive && query.is_ascii();
        let needle_bytes = if ascii_ci {
            query.to_ascii_lowercase().into_bytes()
        } else {
            Vec::new()
        };

        for (row_idx, line) in self.lines.iter().enumerate() {
            if line.plain.is_empty() {
                continue;
            }
            if case_sensitive {
                let mut offset = 0usize;
                while let Some(pos) = line.plain[offset..].find(&needle) {
                    let abs_byte = offset + pos;
                    let col_start = line.plain[..abs_byte].chars().count();
                    results.push(SearchMatch {
                        line: row_idx,
                        col_start,
                        col_end: col_start + needle_chars,
                    });
                    offset = abs_byte + needle.len().max(1);
                }
            } else if ascii_ci && line.plain.is_ascii() {
                // Zero-allocation ASCII case-insensitive scan.
                let hay = line.plain.as_bytes();
                let nlen = needle_bytes.len();
                if hay.len() >= nlen {
                    let first_lo = needle_bytes[0];
                    let first_hi = first_lo.to_ascii_uppercase();
                    let mut pos = 0usize;
                    let limit = hay.len() - nlen;
                    while pos <= limit {
                        let b = hay[pos];
                        if (b == first_lo || b == first_hi)
                            && hay[pos..pos + nlen].eq_ignore_ascii_case(&needle_bytes)
                        {
                            results.push(SearchMatch {
                                line: row_idx,
                                col_start: pos,
                                col_end: pos + nlen,
                            });
                            pos += nlen.max(1);
                        } else {
                            pos += 1;
                        }
                    }
                }
            } else {
                let lowered = line.plain.to_lowercase();
                let mut offset = 0usize;
                while let Some(pos) = lowered[offset..].find(&needle) {
                    let abs_byte = offset + pos;
                    let col_start = lowered[..abs_byte].chars().count();
                    results.push(SearchMatch {
                        line: row_idx,
                        col_start,
                        col_end: col_start + needle_chars,
                    });
                    offset = abs_byte + needle.len().max(1);
                }
            }
        }

        results
    }
}

fn char_to_byte_index(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

fn leading_ansi_len(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    while pos + 2 < bytes.len() && bytes[pos] == 0x1b && bytes[pos + 1] == b'[' {
        let mut i = pos + 2;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b';') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'm' {
            pos = i + 1;
        } else {
            break;
        }
    }
    pos
}
