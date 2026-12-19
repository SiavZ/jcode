// Purpose: Parse groups, commands, scripts and matrix environments into text-renderable expressions.
// Invariants: Bound recursion at MAX_PARSE_DEPTH and preserve unknown commands and unterminated environments.
// Outbound module/file tree:
// crates/jcode-render-core/src/math/parser.rs
// ├── crates/jcode-render-core/src/math/layout.rs
// └── crates/jcode-render-core/src/math/syntax.rs
// Inbound consuming file tree:
// crates/jcode-render-core/src/math/parser.rs
// └── crates/jcode-render-core/src/math.rs
use super::layout::{Expr, MatrixDelimiters};
use super::syntax::{
    command_symbol, find_environment_end, split_matrix, strip_leading_braced_group,
};

const MAX_PARSE_DEPTH: usize = 64;

pub(super) struct Parser<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        Self { source, pos: 0 }
    }

    pub(super) fn parse(mut self) -> Expr {
        self.parse_sequence(None, 0)
    }

    fn parse_sequence(&mut self, terminator: Option<char>, depth: usize) -> Expr {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if Some(ch) == terminator {
                self.bump();
                break;
            }
            let mut atom = self.parse_atom(depth);
            let mut superscript = None;
            let mut subscript = None;
            loop {
                match self.peek() {
                    Some('^') => {
                        self.bump();
                        let next = self.parse_argument(depth + 1);
                        superscript = Some(Box::new(append_expr(superscript.take(), next)));
                    }
                    Some('_') => {
                        self.bump();
                        let next = self.parse_argument(depth + 1);
                        subscript = Some(Box::new(append_expr(subscript.take(), next)));
                    }
                    _ => break,
                }
            }
            if superscript.is_some() || subscript.is_some() {
                atom = Expr::Scripts {
                    base: Box::new(atom),
                    superscript,
                    subscript,
                };
            }
            items.push(atom);
        }
        collapse_sequence(items)
    }

    fn parse_atom(&mut self, depth: usize) -> Expr {
        match self.peek() {
            Some('{') => {
                self.bump();
                if depth >= MAX_PARSE_DEPTH {
                    Expr::Text(self.take_balanced_group())
                } else {
                    self.parse_sequence(Some('}'), depth + 1)
                }
            }
            Some('\\') => self.parse_command(depth),
            Some(ch) if ch.is_whitespace() => {
                while self.peek().is_some_and(char::is_whitespace) {
                    self.bump();
                }
                Expr::Text(" ".to_string())
            }
            Some(ch) => {
                self.bump();
                Expr::Text(ch.to_string())
            }
            None => Expr::Text(String::new()),
        }
    }

    fn parse_argument(&mut self, depth: usize) -> Expr {
        self.skip_spaces();
        if self.peek() == Some('{') {
            self.bump();
            if depth >= MAX_PARSE_DEPTH {
                Expr::Text(self.take_balanced_group())
            } else {
                self.parse_sequence(Some('}'), depth + 1)
            }
        } else {
            self.parse_atom(depth)
        }
    }

    fn parse_command(&mut self, depth: usize) -> Expr {
        self.bump();
        let start = self.pos;
        while self.peek().is_some_and(|ch| ch.is_ascii_alphabetic()) {
            self.bump();
        }
        let word_command = self.pos > start;
        if !word_command {
            self.bump();
        }
        let command = &self.source[start..self.pos];
        let had_separator = word_command && self.peek().is_some_and(char::is_whitespace);
        if word_command {
            self.skip_spaces();
        }

        if depth >= MAX_PARSE_DEPTH {
            return Expr::Text(format!("\\{command}"));
        }

        match command {
            "frac" | "dfrac" | "tfrac" => Expr::Fraction(
                Box::new(self.parse_argument(depth + 1)),
                Box::new(self.parse_argument(depth + 1)),
            ),
            "sqrt" => {
                let index = if self.peek() == Some('[') {
                    self.bump();
                    let raw = self.take_bracketed_raw();
                    Some(Box::new(Parser::new(&raw).parse_sequence(None, depth + 1)))
                } else {
                    None
                };
                Expr::Root(index, Box::new(self.parse_argument(depth + 1)))
            }
            "text" | "textrm" | "textsf" | "texttt" | "operatorname" => {
                Expr::Text(self.parse_argument(depth + 1).compact())
            }
            "begin" => self.parse_environment(depth),
            "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr" | "Bigl"
            | "Bigr" | "biggl" | "biggr" | "Biggl" | "Biggr" => {
                let delimiter = self.parse_delimiter();
                Expr::Text(delimiter)
            }
            "overline" => {
                let body = self.parse_argument(depth + 1).compact();
                Expr::Text(body.chars().flat_map(|ch| [ch, '\u{0305}']).collect())
            }
            "underline" => {
                let body = self.parse_argument(depth + 1).compact();
                Expr::Text(body.chars().flat_map(|ch| [ch, '\u{0332}']).collect())
            }
            "hat" | "widehat" => self.combining_accent('\u{0302}', depth),
            "bar" => self.combining_accent('\u{0304}', depth),
            "vec" => self.combining_accent('\u{20d7}', depth),
            "dot" => self.combining_accent('\u{0307}', depth),
            "ddot" => self.combining_accent('\u{0308}', depth),
            "tilde" | "widetilde" => self.combining_accent('\u{0303}', depth),
            "mathbf" | "mathrm" | "mathit" | "mathsf" | "mathtt" | "mathcal" | "mathbb"
            | "boldsymbol" | "displaystyle" | "scriptstyle" => self.parse_argument(depth + 1),
            "," | ";" | ":" | " " | "quad" => Expr::Text(" ".to_string()),
            "qquad" => Expr::Text("  ".to_string()),
            "!" | "limits" | "nolimits" => Expr::Text(String::new()),
            "\\" => Expr::Text(" ".to_string()),
            _ => {
                let mut rendered =
                    command_symbol(command).unwrap_or_else(|| format!("\\{command}"));
                // The whitespace after a word command terminates the command
                // name in TeX, but readers expect `\alpha \leq \pi` to keep
                // its spacing, so preserve the separator in the output. Skip
                // it before scripts so `\alpha ^2` still reads as α².
                if had_separator && !matches!(self.peek(), Some('^' | '_')) {
                    rendered.push(' ');
                }
                Expr::Text(rendered)
            }
        }
    }

    fn parse_environment(&mut self, depth: usize) -> Expr {
        let name = self.parse_braced_raw();
        let end_marker = format!("\\end{{{name}}}");
        let body_start = self.pos;
        let Some((body_end, consumed)) = find_environment_end(self.source, body_start, &name)
        else {
            let body = &self.source[body_start..];
            self.pos = self.source.len();
            return Expr::Text(format!("\\begin{{{name}}}{body}"));
        };
        let body = &self.source[body_start..body_end];
        self.pos += consumed;

        if matches!(name.as_str(), "equation" | "equation*" | "displaymath") {
            return Parser::new(body).parse_sequence(None, depth + 1);
        }

        let delimiters = match name.as_str() {
            "matrix" | "smallmatrix" | "array" | "aligned" | "aligned*" | "align" | "align*"
            | "split" | "gather" | "gather*" | "gathered" | "multline" | "multline*"
            | "eqnarray" | "eqnarray*" | "cases" | "cases*" => {
                if matches!(name.as_str(), "cases" | "cases*") {
                    MatrixDelimiters::LeftBrace
                } else {
                    MatrixDelimiters::None
                }
            }
            "pmatrix" => MatrixDelimiters::Parentheses,
            "bmatrix" => MatrixDelimiters::Brackets,
            "Bmatrix" => MatrixDelimiters::Braces,
            "vmatrix" => MatrixDelimiters::Bars,
            "Vmatrix" => MatrixDelimiters::DoubleBars,
            _ => return Expr::Text(format!("\\begin{{{name}}}{body}{end_marker}")),
        };

        let body = if name == "array" {
            strip_leading_braced_group(body).unwrap_or(body)
        } else {
            body
        };
        let rows = split_matrix(body)
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| Parser::new(cell.trim()).parse_sequence(None, depth + 1))
                    .collect()
            })
            .collect();
        Expr::Matrix { rows, delimiters }
    }

    fn combining_accent(&mut self, accent: char, depth: usize) -> Expr {
        let body = self.parse_argument(depth + 1).compact();
        Expr::Text(body.chars().flat_map(|ch| [ch, accent]).collect())
    }

    fn parse_delimiter(&mut self) -> String {
        if self.peek() == Some('\\') {
            self.bump();
            let start = self.pos;
            while self.peek().is_some_and(|ch| ch.is_ascii_alphabetic()) {
                self.bump();
            }
            if self.pos == start {
                self.bump();
                return self.source[start..self.pos].to_string();
            }
            let name = &self.source[start..self.pos];
            return command_symbol(name).unwrap_or_else(|| format!("\\{name}"));
        }
        match self.bump() {
            None | Some('.') => String::new(),
            Some(ch) => ch.to_string(),
        }
    }

    fn parse_braced_raw(&mut self) -> String {
        self.skip_spaces();
        if self.peek() != Some('{') {
            return String::new();
        }
        self.bump();
        self.take_until('}')
    }

    fn take_until(&mut self, terminator: char) -> String {
        let start = self.pos;
        while self.peek().is_some_and(|ch| ch != terminator) {
            self.bump();
        }
        let out = self.source[start..self.pos].to_string();
        if self.peek() == Some(terminator) {
            self.bump();
        }
        out
    }

    fn take_balanced_group(&mut self) -> String {
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(ch) = self.bump() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return self.source[start..self.pos - 1].to_string();
                    }
                }
                '\\' => {
                    self.bump();
                }
                _ => {}
            }
        }
        self.source[start..self.pos].to_string()
    }

    fn take_bracketed_raw(&mut self) -> String {
        let start = self.pos;
        let mut brackets = 1usize;
        let mut braces = 0usize;
        while let Some(ch) = self.bump() {
            match ch {
                '\\' => {
                    self.bump();
                }
                '{' => braces += 1,
                '}' => braces = braces.saturating_sub(1),
                '[' if braces == 0 => brackets += 1,
                ']' if braces == 0 => {
                    brackets -= 1;
                    if brackets == 0 {
                        return self.source[start..self.pos - 1].to_string();
                    }
                }
                _ => {}
            }
        }
        self.source[start..self.pos].to_string()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    fn peek(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }
}

fn collapse_sequence(items: Vec<Expr>) -> Expr {
    match <[Expr; 1]>::try_from(items) {
        Ok([item]) => item,
        Err(items) => Expr::Sequence(items),
    }
}

fn append_expr(existing: Option<Box<Expr>>, next: Expr) -> Expr {
    match existing.map(|expr| *expr) {
        Some(Expr::Sequence(mut items)) => {
            items.push(next);
            Expr::Sequence(items)
        }
        Some(existing) => Expr::Sequence(vec![existing, next]),
        None => next,
    }
}
