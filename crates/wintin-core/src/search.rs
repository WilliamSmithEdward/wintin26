//! Fast, zero-dependency, ReDoS-proof Thompson NFA regex matcher and structured
//! UIA output query engine (`tail`, `since=<seq>`, `find=`, `regex=`) for AI
//! agent (Cubit) scrollback inspection.

use crate::screen::ScreenBuffer;

/// Default line count for UIA `Terminal output (<name>)`.
pub const UIA_DEFAULT_TAIL_LINES: usize = 300;
/// Maximum lines returned by any single UIA query.
pub const UIA_MAX_LINES: usize = 5000;
/// Default max matching lines returned by `find=` / `regex=` queries.
pub const UIA_DEFAULT_SEARCH_LIMIT: usize = 300;

/// Character matcher for a single NFA transition.
#[derive(Debug, Clone)]
enum CharMatcher {
    Any,
    Literal(char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
        specials: Vec<CharMatcher>,
    },
}

impl CharMatcher {
    fn matches(&self, ch: char, ci: bool) -> bool {
        let c = if ci { ch.to_ascii_lowercase() } else { ch };
        match self {
            CharMatcher::Any => ch != '\n' && ch != '\r',
            CharMatcher::Literal(lit) => c == if ci { lit.to_ascii_lowercase() } else { *lit },
            CharMatcher::Digit => ch.is_ascii_digit(),
            CharMatcher::NonDigit => !ch.is_ascii_digit(),
            CharMatcher::Word => ch.is_ascii_alphanumeric() || ch == '_',
            CharMatcher::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
            CharMatcher::Space => ch.is_whitespace(),
            CharMatcher::NonSpace => !ch.is_whitespace(),
            CharMatcher::Class {
                negated,
                ranges,
                specials,
            } => {
                let mut hit = false;
                for &(lo, hi) in ranges {
                    let lo_c = if ci { lo.to_ascii_lowercase() } else { lo };
                    let hi_c = if ci { hi.to_ascii_lowercase() } else { hi };
                    if c >= lo_c && c <= hi_c {
                        hit = true;
                        break;
                    }
                }
                if !hit {
                    for sp in specials {
                        if sp.matches(ch, ci) {
                            hit = true;
                            break;
                        }
                    }
                }
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum NfaState {
    Match,
    StartAnchor(usize),
    EndAnchor(usize),
    Split(usize, usize),
    Consume(CharMatcher, usize),
}

/// Reusable NFA simulation buffers so searching 200,000+ scrollback lines
/// performs zero per-line or per-transition heap allocations.
struct NfaScratch {
    cur: Vec<usize>,
    next: Vec<usize>,
    visited: Vec<u32>,
    stack: Vec<usize>,
    epoch: u32,
}

impl NfaScratch {
    fn new(num_states: usize) -> Self {
        Self {
            cur: Vec::with_capacity(num_states),
            next: Vec::with_capacity(num_states),
            visited: vec![0u32; num_states],
            stack: Vec::with_capacity(num_states),
            epoch: 1,
        }
    }

    #[inline]
    fn bump_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.visited.fill(0);
            self.epoch = 1;
        }
    }
}

/// Linear-time, ReDoS-proof Thompson NFA regex matcher.
#[derive(Debug, Clone)]
pub struct MiniRegex {
    states: Vec<NfaState>,
    start: usize,
    case_insensitive: bool,
}

impl MiniRegex {
    pub fn compile(pattern: &str, case_insensitive: bool) -> Result<Self, String> {
        let (pat, ci) = if let Some(rest) = pattern.strip_prefix("(?i)") {
            (rest, true)
        } else {
            (pattern, case_insensitive)
        };
        let chars: Vec<char> = pat.chars().collect();
        let mut parser = RegexParser {
            chars: &chars,
            pos: 0,
            states: Vec::new(),
        };
        let (start, outs) = parser.parse_alternation()?;
        if parser.pos < parser.chars.len() {
            return Err("unexpected ')' in regex".to_string());
        }
        let match_id = parser.push(NfaState::Match);
        parser.patch(&outs, match_id);
        Ok(Self {
            states: parser.states,
            start,
            case_insensitive: ci,
        })
    }

    /// Return true if `text` matches anywhere (honoring `^` and `$` anchors).
    pub fn is_match(&self, text: &str) -> bool {
        let mut scratch = NfaScratch::new(self.states.len());
        self.is_match_with_scratch(text, &mut scratch)
    }

    fn is_match_with_scratch(&self, text: &str, scratch: &mut NfaScratch) -> bool {
        scratch.cur.clear();
        scratch.bump_epoch();
        let mut iter = text.chars().peekable();
        let mut at_start = true;

        loop {
            let at_end = iter.peek().is_none();
            self.add_state(self.start, at_start, at_end, scratch, false);
            if scratch
                .cur
                .iter()
                .any(|&st| matches!(self.states[st], NfaState::Match))
            {
                return true;
            }
            let Some(ch) = iter.next() else {
                break;
            };
            at_start = false;
            let next_at_end = iter.peek().is_none();
            scratch.next.clear();
            scratch.bump_epoch();
            for i in 0..scratch.cur.len() {
                let st = scratch.cur[i];
                if let NfaState::Consume(ref m, target) = self.states[st] {
                    if m.matches(ch, self.case_insensitive) {
                        self.add_state(target, false, next_at_end, scratch, true);
                    }
                }
            }
            std::mem::swap(&mut scratch.cur, &mut scratch.next);
        }

        scratch
            .cur
            .iter()
            .any(|&st| matches!(self.states[st], NfaState::Match))
    }

    fn add_state(
        &self,
        id: usize,
        at_start: bool,
        at_end: bool,
        scratch: &mut NfaScratch,
        to_next: bool,
    ) {
        scratch.stack.clear();
        scratch.stack.push(id);
        let epoch = scratch.epoch;
        while let Some(st) = scratch.stack.pop() {
            if scratch.visited[st] == epoch {
                continue;
            }
            scratch.visited[st] = epoch;
            match self.states[st] {
                NfaState::Split(a, b) => {
                    scratch.stack.push(b);
                    scratch.stack.push(a);
                }
                NfaState::StartAnchor(next) => {
                    if at_start {
                        scratch.stack.push(next);
                    }
                }
                NfaState::EndAnchor(next) => {
                    if at_end {
                        scratch.stack.push(next);
                    }
                }
                NfaState::Match | NfaState::Consume(_, _) => {
                    if to_next {
                        scratch.next.push(st);
                    } else {
                        scratch.cur.push(st);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum OutSlot {
    Single(usize),
    SplitA(usize),
    SplitB(usize),
}

struct RegexParser<'a> {
    chars: &'a [char],
    pos: usize,
    states: Vec<NfaState>,
}

impl<'a> RegexParser<'a> {
    fn push(&mut self, st: NfaState) -> usize {
        let id = self.states.len();
        self.states.push(st);
        id
    }

    fn patch(&mut self, outs: &[OutSlot], target: usize) {
        for &slot in outs {
            match slot {
                OutSlot::Single(id) => match &mut self.states[id] {
                    NfaState::StartAnchor(n)
                    | NfaState::EndAnchor(n)
                    | NfaState::Consume(_, n) => *n = target,
                    _ => {}
                },
                OutSlot::SplitA(id) => {
                    if let NfaState::Split(a, _) = &mut self.states[id] {
                        *a = target;
                    }
                }
                OutSlot::SplitB(id) => {
                    if let NfaState::Split(_, b) = &mut self.states[id] {
                        *b = target;
                    }
                }
            }
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn parse_alternation(&mut self) -> Result<(usize, Vec<OutSlot>), String> {
        let (mut start, mut outs) = self.parse_concat()?;
        while self.peek() == Some('|') {
            self.pos += 1;
            let (s2, o2) = self.parse_concat()?;
            let split = self.push(NfaState::Split(start, s2));
            start = split;
            outs.extend(o2);
        }
        Ok((start, outs))
    }

    fn parse_concat(&mut self) -> Result<(usize, Vec<OutSlot>), String> {
        let mut head: Option<(usize, Vec<OutSlot>)> = None;
        while let Some(c) = self.peek() {
            if c == ')' || c == '|' {
                break;
            }
            let frag = self.parse_quantified()?;
            head = match head {
                None => Some(frag),
                Some((s1, o1)) => {
                    self.patch(&o1, frag.0);
                    Some((s1, frag.1))
                }
            };
        }
        if let Some(h) = head {
            Ok(h)
        } else {
            // Empty fragment (epsilon)
            let split = self.push(NfaState::Split(0, 0));
            Ok((split, vec![OutSlot::SplitA(split), OutSlot::SplitB(split)]))
        }
    }

    fn parse_quantified(&mut self) -> Result<(usize, Vec<OutSlot>), String> {
        let start_pos = self.pos;
        let (mut s, mut outs) = self.parse_atom()?;
        while let Some(q) = self.peek() {
            match q {
                '*' => {
                    self.pos += 1;
                    if self.peek() == Some('?') {
                        self.pos += 1;
                    }
                    let split = self.push(NfaState::Split(s, 0));
                    self.patch(&outs, split);
                    s = split;
                    outs = vec![OutSlot::SplitB(split)];
                }
                '+' => {
                    self.pos += 1;
                    if self.peek() == Some('?') {
                        self.pos += 1;
                    }
                    let split = self.push(NfaState::Split(s, 0));
                    self.patch(&outs, split);
                    outs = vec![OutSlot::SplitB(split)];
                }
                '?' => {
                    self.pos += 1;
                    if self.peek() == Some('?') {
                        self.pos += 1;
                    }
                    let split = self.push(NfaState::Split(s, 0));
                    s = split;
                    outs.push(OutSlot::SplitB(split));
                }
                '{' => {
                    let atom_end = self.pos;
                    if let Some((min_rep, max_rep)) = self.try_parse_brace_quantifier() {
                        if self.peek() == Some('?') {
                            self.pos += 1;
                        }
                        let end_pos = self.pos;
                        // Rebuild bounded repetition cleanly from the atom slice.
                        let atom_slice = &self.chars[start_pos..atom_end];
                        let mut built: Option<(usize, Vec<OutSlot>)> = None;
                        let capped_min = min_rep.min(32);
                        for _ in 0..capped_min {
                            let frag = self.parse_slice_atom(atom_slice)?;
                            built = match built {
                                None => Some(frag),
                                Some((bs, bo)) => {
                                    self.patch(&bo, frag.0);
                                    Some((bs, frag.1))
                                }
                            };
                        }
                        match max_rep {
                            Some(max_r) => {
                                let extra = max_r.min(32).saturating_sub(capped_min);
                                for _ in 0..extra {
                                    let (fs, mut fo) = self.parse_slice_atom(atom_slice)?;
                                    let split = self.push(NfaState::Split(fs, 0));
                                    fo.push(OutSlot::SplitB(split));
                                    built = match built {
                                        None => Some((split, fo)),
                                        Some((bs, bo)) => {
                                            self.patch(&bo, split);
                                            Some((bs, fo))
                                        }
                                    };
                                }
                            }
                            None => {
                                let (fs, fo) = self.parse_slice_atom(atom_slice)?;
                                let split = self.push(NfaState::Split(fs, 0));
                                self.patch(&fo, split);
                                let star = (split, vec![OutSlot::SplitB(split)]);
                                built = match built {
                                    None => Some(star),
                                    Some((bs, bo)) => {
                                        self.patch(&bo, star.0);
                                        Some((bs, star.1))
                                    }
                                };
                            }
                        }
                        self.pos = end_pos;
                        if let Some(b) = built {
                            s = b.0;
                            outs = b.1;
                        } else {
                            let split = self.push(NfaState::Split(0, 0));
                            s = split;
                            outs = vec![OutSlot::SplitA(split), OutSlot::SplitB(split)];
                        }
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        Ok((s, outs))
    }

    fn parse_slice_atom(&mut self, slice: &[char]) -> Result<(usize, Vec<OutSlot>), String> {
        let mut sub = RegexParser {
            chars: slice,
            pos: 0,
            states: std::mem::take(&mut self.states),
        };
        let res = sub.parse_atom();
        self.states = sub.states;
        res
    }

    fn try_parse_brace_quantifier(&mut self) -> Option<(usize, Option<usize>)> {
        let saved = self.pos;
        if self.peek() != Some('{') {
            return None;
        }
        self.pos += 1;
        let min_rep = self.read_usize()?;
        match self.peek() {
            Some('}') => {
                self.pos += 1;
                Some((min_rep, Some(min_rep)))
            }
            Some(',') => {
                self.pos += 1;
                if self.peek() == Some('}') {
                    self.pos += 1;
                    Some((min_rep, None))
                } else {
                    let max_rep = self.read_usize()?;
                    if self.peek() == Some('}') {
                        self.pos += 1;
                        Some((min_rep, Some(max_rep)))
                    } else {
                        self.pos = saved;
                        None
                    }
                }
            }
            _ => {
                self.pos = saved;
                None
            }
        }
    }

    fn read_usize(&mut self) -> Option<usize> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse::<usize>().ok()
    }

    fn parse_atom(&mut self) -> Result<(usize, Vec<OutSlot>), String> {
        let c = self
            .peek()
            .ok_or_else(|| "unexpected end of regex".to_string())?;
        match c {
            '(' => {
                self.pos += 1;
                // Ignore non-capturing `(?:...)` prefix if present.
                if self.chars.get(self.pos) == Some(&'?')
                    && self.chars.get(self.pos + 1) == Some(&':')
                {
                    self.pos += 2;
                }
                let frag = self.parse_alternation()?;
                if self.peek() != Some(')') {
                    return Err("unclosed '(' in regex".to_string());
                }
                self.pos += 1;
                Ok(frag)
            }
            '^' => {
                self.pos += 1;
                let id = self.push(NfaState::StartAnchor(0));
                Ok((id, vec![OutSlot::Single(id)]))
            }
            '$' => {
                self.pos += 1;
                let id = self.push(NfaState::EndAnchor(0));
                Ok((id, vec![OutSlot::Single(id)]))
            }
            '.' => {
                self.pos += 1;
                let id = self.push(NfaState::Consume(CharMatcher::Any, 0));
                Ok((id, vec![OutSlot::Single(id)]))
            }
            '[' => self.parse_char_class(),
            '\\' => {
                self.pos += 1;
                let m = self.parse_escape()?;
                let id = self.push(NfaState::Consume(m, 0));
                Ok((id, vec![OutSlot::Single(id)]))
            }
            '*' | '+' | '?' => Err(format!("unexpected quantifier '{c}'")),
            lit => {
                self.pos += 1;
                let id = self.push(NfaState::Consume(CharMatcher::Literal(lit), 0));
                Ok((id, vec![OutSlot::Single(id)]))
            }
        }
    }

    fn parse_escape(&mut self) -> Result<CharMatcher, String> {
        let ch = self
            .peek()
            .ok_or_else(|| "trailing backslash in regex".to_string())?;
        self.pos += 1;
        Ok(match ch {
            'd' => CharMatcher::Digit,
            'D' => CharMatcher::NonDigit,
            'w' => CharMatcher::Word,
            'W' => CharMatcher::NonWord,
            's' => CharMatcher::Space,
            'S' => CharMatcher::NonSpace,
            't' => CharMatcher::Literal('\t'),
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            other => CharMatcher::Literal(other),
        })
    }

    fn parse_char_class(&mut self) -> Result<(usize, Vec<OutSlot>), String> {
        self.pos += 1; // skip '['
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        let mut specials = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == ']' && !first {
                self.pos += 1;
                let id = self.push(NfaState::Consume(
                    CharMatcher::Class {
                        negated,
                        ranges,
                        specials,
                    },
                    0,
                ));
                return Ok((id, vec![OutSlot::Single(id)]));
            }
            first = false;
            if c == '\\' {
                self.pos += 1;
                let esc = self.parse_escape()?;
                if let CharMatcher::Literal(l) = esc {
                    ranges.push((l, l));
                } else {
                    specials.push(esc);
                }
            } else {
                self.pos += 1;
                if self.peek() == Some('-')
                    && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']')
                {
                    self.pos += 1; // skip '-'
                    let hi = self.peek().unwrap();
                    self.pos += 1;
                    ranges.push((c, hi));
                } else {
                    ranges.push((c, c));
                }
            }
        }
        Err("unclosed '[' in regex".to_string())
    }
}

/// Configurable UIA output query set via `ValuePattern.SetValue` on
/// `Output tail lines (<session_name>)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiaOutputQuery {
    /// Return the last `N` lines (`1..=UIA_MAX_LINES`, default `300`).
    Tail(usize),
    /// Return only lines appended after monotonic sequence number `seq`.
    Since(u64),
    /// Selective substring or regex search over all lines (or optionally last `X` lines).
    Search {
        pattern: String,
        is_regex: bool,
        case_sensitive: bool,
        /// `None` searches the entire scrollback buffer; `Some(x)` searches only the last `x` lines.
        last: Option<usize>,
        /// Maximum matching lines to return (default `300`, max `5000`).
        limit: usize,
        /// Optional context lines before and after each match (`0..=10`).
        context: usize,
    },
}

impl Default for UiaOutputQuery {
    fn default() -> Self {
        Self::Tail(UIA_DEFAULT_TAIL_LINES)
    }
}

/// Monotonic sequence number of the latest non-empty line in `buf` (excluding
/// any trailing empty cursor line created by `\r\n`), so `since=<seq>` returns
/// every newly arrived line cleanly without off-by-one skips.
pub fn effective_seq(buf: &ScreenBuffer) -> u64 {
    let slice = buf.lines();
    let mut len = slice.len();
    if len > 0 && slice[len - 1].plain.is_empty() {
        len -= 1;
    }
    buf.purged_lines() + len as u64
}

impl UiaOutputQuery {
    /// Parse a UIA query string from `Output tail lines (<name>)`.
    ///
    /// Supported forms:
    /// - `"300"`, `"lines=50"`, `"tail=100"`, `"default"`
    /// - `"since=1420"` (incremental delta from monotonic line sequence `seq`)
    /// - `"find=tells you"` (optional `; last=500; limit=50; case=1; ctx=1`)
    /// - `"regex=^\\d+H \\d+V|tells you"` (optional `; last=500; limit=50; case=1; ctx=1`)
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
            return Some(Self::Tail(UIA_DEFAULT_TAIL_LINES));
        }

        // Plain integer -> Tail(N)
        if let Ok(n) = trimmed.parse::<usize>() {
            return Some(Self::Tail(n.clamp(1, UIA_MAX_LINES)));
        }

        // Simple prefix forms without options
        if let Some(rest) = trimmed
            .strip_prefix("lines=")
            .or_else(|| trimmed.strip_prefix("tail="))
        {
            if let Ok(n) = rest.trim().parse::<usize>() {
                return Some(Self::Tail(n.clamp(1, UIA_MAX_LINES)));
            }
        }
        if let Some(rest) = trimmed.strip_prefix("since=") {
            if let Ok(seq) = rest.trim().parse::<u64>() {
                return Some(Self::Since(seq));
            }
        }

        // Structured semicolon-delimited search query: `find=...` or `regex=...`
        let mut pattern: Option<String> = None;
        let mut is_regex = false;
        let mut case_sensitive = false;
        let mut last: Option<usize> = None;
        let mut limit = UIA_DEFAULT_SEARCH_LIMIT;
        let mut context = 0usize;

        for part in trimmed.split(';') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if let Some(v) = p.strip_prefix("regex=") {
                pattern = Some(v.to_string());
                is_regex = true;
            } else if let Some(v) = p.strip_prefix("find=") {
                pattern = Some(v.to_string());
                is_regex = false;
            } else if let Some(v) = p.strip_prefix("last=") {
                if v.trim().eq_ignore_ascii_case("all") {
                    last = None;
                } else if let Ok(n) = v.trim().parse::<usize>() {
                    last = Some(n.max(1));
                }
            } else if let Some(v) = p.strip_prefix("limit=") {
                if let Ok(n) = v.trim().parse::<usize>() {
                    limit = n.clamp(1, UIA_MAX_LINES);
                }
            } else if let Some(v) = p.strip_prefix("case=") {
                let low = v.trim().to_ascii_lowercase();
                case_sensitive = matches!(low.as_str(), "1" | "true" | "yes");
            } else if let Some(v) = p.strip_prefix("ctx=").or_else(|| p.strip_prefix("context=")) {
                if let Ok(n) = v.trim().parse::<usize>() {
                    context = n.min(10);
                }
            }
        }

        pattern.map(|pat| Self::Search {
            pattern: pat,
            is_regex,
            case_sensitive,
            last,
            limit,
            context,
        })
    }

    /// Compact descriptor exposed in `Session status (<name>)` (`mode=...`).
    pub fn status_tag(&self) -> String {
        match self {
            Self::Tail(n) => format!("tail:{n}"),
            Self::Since(seq) => format!("since:{seq}"),
            Self::Search {
                is_regex,
                last,
                ..
            } => {
                let kind = if *is_regex { "regex" } else { "find" };
                match last {
                    Some(n) => format!("{kind}:last:{n}"),
                    None => format!("{kind}:all"),
                }
            }
        }
    }

    /// Canonical string value exposed on `Output tail lines (<name>)`.
    pub fn display_value(&self) -> String {
        match self {
            Self::Tail(n) => n.to_string(),
            Self::Since(seq) => format!("since={seq}"),
            Self::Search {
                pattern,
                is_regex,
                case_sensitive,
                last,
                limit,
                context,
            } => {
                let mut s = if *is_regex {
                    format!("regex={pattern}")
                } else {
                    format!("find={pattern}")
                };
                if let Some(n) = last {
                    s.push_str(&format!("; last={n}"));
                }
                if *limit != UIA_DEFAULT_SEARCH_LIMIT {
                    s.push_str(&format!("; limit={limit}"));
                }
                if *case_sensitive {
                    s.push_str("; case=1");
                }
                if *context > 0 {
                    s.push_str(&format!("; ctx={context}"));
                }
                s
            }
        }
    }

    /// Execute the query against `buf` and return the formatted plain-text output.
    pub fn execute(&self, buf: &ScreenBuffer) -> String {
        let slice = buf.lines();
        let total = slice.len();
        let base_seq = buf.purged_lines();

        match self {
            Self::Tail(max_lines) => {
                let start = total.saturating_sub(*max_lines);
                join_plain_lines(slice, start)
            }
            Self::Since(since_seq) => {
                let mut eff_total = total;
                if eff_total > 0 && slice[eff_total - 1].plain.is_empty() {
                    eff_total -= 1;
                }
                let end_seq = base_seq + eff_total as u64;
                if *since_seq >= end_seq {
                    return String::new();
                }
                let start = since_seq.saturating_sub(base_seq) as usize;
                let capped_start = start.max(eff_total.saturating_sub(UIA_MAX_LINES));
                join_plain_range(slice, capped_start, eff_total)
            }
            Self::Search {
                pattern,
                is_regex,
                case_sensitive,
                last,
                limit,
                context,
            } => {
                if pattern.is_empty() {
                    return String::new();
                }
                let start_idx = match last {
                    Some(n) => total.saturating_sub(*n),
                    None => 0,
                };
                let compiled_regex = if *is_regex {
                    match MiniRegex::compile(pattern, !*case_sensitive) {
                        Ok(re) => Some(re),
                        Err(err) => return format!("#REGEX_ERROR: {err}"),
                    }
                } else {
                    None
                };
                let mut nfa_scratch = compiled_regex
                    .as_ref()
                    .map(|re| NfaScratch::new(re.states.len()));

                // Collect matching indices (keeping the most recent `limit` matches).
                let mut matched_indices: Vec<usize> = Vec::new();
                for (offset, line) in slice.iter().skip(start_idx).enumerate() {
                    let idx = start_idx + offset;
                    let hit = if let (Some(re), Some(sc)) =
                        (compiled_regex.as_ref(), nfa_scratch.as_mut())
                    {
                        re.is_match_with_scratch(&line.plain, sc)
                    } else if *case_sensitive {
                        line.plain.contains(pattern.as_str())
                    } else {
                        contains_ascii_case_insensitive(&line.plain, pattern.as_str())
                    };
                    if hit {
                        matched_indices.push(idx);
                    }
                }

                if matched_indices.is_empty() {
                    return String::new();
                }

                if matched_indices.len() > *limit {
                    let drop_n = matched_indices.len() - *limit;
                    matched_indices.drain(0..drop_n);
                }

                // Expand optional context lines and deduplicate in chronological order.
                let mut out_indices: Vec<usize> = Vec::with_capacity(matched_indices.len() * (1 + context * 2));
                for m_idx in matched_indices {
                    let lo = m_idx.saturating_sub(*context).max(start_idx);
                    let hi = (m_idx + *context + 1).min(total);
                    for i in lo..hi {
                        if out_indices.last().copied() != Some(i) {
                            out_indices.push(i);
                        }
                    }
                }

                let cap: usize = out_indices
                    .iter()
                    .map(|&i| slice[i].plain.len() + 14)
                    .sum();
                let mut out = String::with_capacity(cap);
                for (k, i) in out_indices.into_iter().enumerate() {
                    if k > 0 {
                        out.push('\n');
                    }
                    let seq = base_seq + i as u64 + 1;
                    out.push('[');
                    out.push_str(&seq.to_string());
                    out.push_str("] ");
                    out.push_str(&slice[i].plain);
                }
                out
            }
        }
    }
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    let h = haystack.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn join_plain_lines(
    lines: &std::collections::VecDeque<crate::screen::ScreenLine>,
    start: usize,
) -> String {
    join_plain_range(lines, start, lines.len())
}

fn join_plain_range(
    lines: &std::collections::VecDeque<crate::screen::ScreenLine>,
    start: usize,
    end: usize,
) -> String {
    let count = end.saturating_sub(start);
    let cap: usize = lines
        .iter()
        .skip(start)
        .take(count)
        .map(|l| l.plain.len() + 1)
        .sum();
    let mut out = String::with_capacity(cap);
    for (idx, line) in lines.iter().skip(start).take(count).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(&line.plain);
    }
    out
}
