//! Expression evaluator for `#math` and `#if` ported from `old-source/IVARS.c`.
//!
//! Supports all WinTin expression features:
//! - String comparisons: `[left]=[right]`, `[left]==[right]`, `[left]>[right]` (right is substring of left),
//!   `[left]<[right]` (left is substring of right)
//! - Boolean literals `T` (1) and `F` (0)
//! - Signed integers and parentheses `(...)`
//! - Unary `!` and `-`
//! - Operators with proper left-associative precedence:
//!   `*`, `/` (div-by-zero returns 0 safely or guards like IVARS.c), `+`, `-`,
//!   `>`, `>=`, `<`, `<=`, `=`/`==`, `!=`, `&`/`&&`, `|`/`||`.

/// Error returned when an `#if` or `#math` expression is malformed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalError {
    UnmatchedParentheses,
    InvalidExpression(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    Not,
    Mul,
    Div,
    Add,
    Sub,
    Gt,
    Ge,
    Lt,
    Le,
    Eq,
    Ne,
    And,
    Or,
    Num(i64),
}

/// Evaluate a WinTin `#if` / `#math` expression string.
pub fn eval_expression(input: &str) -> Result<i64, EvalError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }

    let tokens = tokenize(trimmed)?;
    if tokens.is_empty() {
        return Ok(0);
    }

    let mut parser = ExprParser {
        tokens: &tokens,
        pos: 0,
        source: input,
    };
    let val = parser.parse_or()?;
    if parser.pos < parser.tokens.len() {
        if matches!(parser.tokens[parser.pos], Token::RParen) {
            return Err(EvalError::UnmatchedParentheses);
        }
        return Err(EvalError::InvalidExpression(input.to_string()));
    }
    Ok(val)
}

fn tokenize(input: &str) -> Result<Vec<Token>, EvalError> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'[' => {
                // Inline string comparison inside a larger boolean expression, e.g. `([a]=[a]) && (1=1)`.
                let slice = &input[i..];
                if let Some((val, consumed)) = parse_inline_string_cmp(slice) {
                    tokens.push(Token::Num(if val { 1 } else { 0 }));
                    i += consumed;
                } else {
                    return Err(EvalError::InvalidExpression(input.to_string()));
                }
            }
            b'(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            b')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            b'!' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    tokens.push(Token::Not);
                    i += 1;
                }
            }
            b'*' => {
                tokens.push(Token::Mul);
                i += 1;
            }
            b'/' => {
                tokens.push(Token::Div);
                i += 1;
            }
            b'+' => {
                tokens.push(Token::Add);
                i += 1;
            }
            b'-' => {
                // Treat '-' as binary subtraction when preceded by a value or ')';
                // otherwise treat as unary negation or negative integer literal.
                let prev_is_val = matches!(tokens.last(), Some(Token::Num(_) | Token::RParen));
                if prev_is_val {
                    tokens.push(Token::Sub);
                    i += 1;
                } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    let num = input[start..i]
                        .parse::<i64>()
                        .map_err(|_| EvalError::InvalidExpression(input.to_string()))?;
                    tokens.push(Token::Num(num));
                } else {
                    tokens.push(Token::Sub);
                    i += 1;
                }
            }
            b'>' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            b'<' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            b'=' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                    i += 2;
                } else {
                    i += 1;
                }
                tokens.push(Token::Eq);
            }
            b'&' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                    i += 2;
                } else {
                    i += 1;
                }
                tokens.push(Token::And);
            }
            b'|' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'|' {
                    i += 2;
                } else {
                    i += 1;
                }
                tokens.push(Token::Or);
            }
            b'0'..=b'9' => {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let num = input[start..i]
                    .parse::<i64>()
                    .map_err(|_| EvalError::InvalidExpression(input.to_string()))?;
                tokens.push(Token::Num(num));
            }
            b'T' => {
                tokens.push(Token::Num(1));
                i += 1;
            }
            b'F' => {
                tokens.push(Token::Num(0));
                i += 1;
            }
            _ => return Err(EvalError::InvalidExpression(input.to_string())),
        }
    }

    Ok(tokens)
}

fn parse_inline_string_cmp(s: &str) -> Option<(bool, usize)> {
    let rest = s.strip_prefix('[')?;
    let end_left = rest.find(']')?;
    let left = &rest[..end_left];
    let after_left = &rest[end_left + 1..];

    let open_right = after_left.find('[')?;
    let op_part = after_left[..open_right].trim();
    let op = match op_part {
        ">" => 1i8,
        "<" => 2,
        "=" | "==" => -1,
        "!=" => -2,
        _ => {
            // Preserve lenient scanning if spaces or extra chars appear around op.
            if op_part.contains("!=") {
                -2
            } else if op_part.contains('>') {
                1
            } else if op_part.contains('<') {
                2
            } else if op_part.contains('=') {
                -1
            } else {
                return None;
            }
        }
    };

    let right_rest = &after_left[open_right + 1..];
    let end_right = right_rest.find(']')?;
    let right = &right_rest[..end_right];
    let consumed = 1 + end_left + 1 + open_right + 1 + end_right + 1;

    let matched = match op {
        1 => left.contains(right),
        2 => right.contains(left),
        -1 => left == right,
        -2 => left != right,
        _ => false,
    };
    Some((matched, consumed))
}

struct ExprParser<'a> {
    tokens: &'a [Token],
    pos: usize,
    source: &'a str,
}

impl<'a> ExprParser<'a> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn parse_or(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            lhs = i64::from(lhs != 0 || rhs != 0);
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_eq()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.pos += 1;
            let rhs = self.parse_eq()?;
            lhs = i64::from(lhs != 0 && rhs != 0);
        }
        Ok(lhs)
    }

    fn parse_eq(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_rel()?;
        loop {
            match self.peek() {
                Some(Token::Eq) => {
                    self.pos += 1;
                    let rhs = self.parse_rel()?;
                    lhs = i64::from(lhs == rhs);
                }
                Some(Token::Ne) => {
                    self.pos += 1;
                    let rhs = self.parse_rel()?;
                    lhs = i64::from(lhs != rhs);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_rel(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_add()?;
        loop {
            match self.peek() {
                Some(Token::Gt) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = i64::from(lhs > rhs);
                }
                Some(Token::Ge) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = i64::from(lhs >= rhs);
                }
                Some(Token::Lt) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = i64::from(lhs < rhs);
                }
                Some(Token::Le) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = i64::from(lhs <= rhs);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(Token::Add) => {
                    self.pos += 1;
                    let rhs = self.parse_mul()?;
                    lhs = lhs.wrapping_add(rhs);
                }
                Some(Token::Sub) => {
                    self.pos += 1;
                    let rhs = self.parse_mul()?;
                    lhs = lhs.wrapping_sub(rhs);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<i64, EvalError> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Token::Mul) => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    lhs = lhs.wrapping_mul(rhs);
                }
                Some(Token::Div) => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    // Mirrors IVARS.c guard: divide by 1 instead of crashing on 0.
                    let denom = if rhs == 0 { 1 } else { rhs };
                    lhs = lhs.wrapping_div(denom);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<i64, EvalError> {
        match self.peek() {
            Some(Token::Not) => {
                self.pos += 1;
                let v = self.parse_unary()?;
                Ok(i64::from(v == 0))
            }
            Some(Token::Sub) => {
                self.pos += 1;
                let v = self.parse_unary()?;
                Ok(v.wrapping_neg())
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<i64, EvalError> {
        match self.peek() {
            Some(Token::Num(n)) => {
                let v = *n;
                self.pos += 1;
                Ok(v)
            }
            Some(Token::LParen) => {
                self.pos += 1;
                let v = self.parse_or()?;
                match self.peek() {
                    Some(Token::RParen) => {
                        self.pos += 1;
                        Ok(v)
                    }
                    _ => Err(EvalError::UnmatchedParentheses),
                }
            }
            _ => Err(EvalError::InvalidExpression(self.source.to_string())),
        }
    }
}
