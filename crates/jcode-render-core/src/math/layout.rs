// Purpose: Lay out fractions, radicals, scripts and matrices from the parsed expression tree.
// Invariants: Use display columns for padding and retain a grouped or stacked fallback for unsupported script characters.
// Outbound module/file tree:
// crates/jcode-render-core/src/math/layout.rs
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-render-core/src/math/layout.rs
// ├── crates/jcode-render-core/src/math.rs
// └── crates/jcode-render-core/src/math/parser.rs
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Expr {
    Sequence(Vec<Expr>),
    Text(String),
    Fraction(Box<Expr>, Box<Expr>),
    Root(Option<Box<Expr>>, Box<Expr>),
    Scripts {
        base: Box<Expr>,
        superscript: Option<Box<Expr>>,
        subscript: Option<Box<Expr>>,
    },
    Matrix {
        rows: Vec<Vec<Expr>>,
        delimiters: MatrixDelimiters,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MatrixDelimiters {
    None,
    Parentheses,
    Brackets,
    Braces,
    LeftBrace,
    Bars,
    DoubleBars,
}

impl Expr {
    pub(super) fn compact(&self) -> String {
        match self {
            Self::Sequence(items) => items.iter().map(Self::compact).collect(),
            Self::Text(text) => text.clone(),
            Self::Fraction(numerator, denominator) => {
                let numerator = compact_group(numerator);
                let denominator = compact_group(denominator);
                format!("{numerator}⁄{denominator}")
            }
            Self::Root(index, radicand) => match index {
                Some(index) => format!(
                    "{}√{}",
                    superscript_or_group(&index.compact()),
                    compact_group(radicand)
                ),
                None => format!("√{}", compact_group(radicand)),
            },
            Self::Scripts {
                base,
                superscript,
                subscript,
            } => {
                let mut out = base.compact();
                if let Some(subscript) = subscript {
                    let script = subscript.compact();
                    out.push_str(&subscript_or_group(&script));
                }
                if let Some(superscript) = superscript {
                    let script = superscript.compact();
                    out.push_str(&superscript_or_group(&script));
                }
                out
            }
            Self::Matrix { rows, delimiters } => {
                let body = rows
                    .iter()
                    .map(|row| row.iter().map(Self::compact).collect::<Vec<_>>().join(", "))
                    .collect::<Vec<_>>()
                    .join("; ");
                let (left, right) = delimiters.compact_pair();
                format!("{left}{body}{right}")
            }
        }
    }

    pub(super) fn layout(&self) -> MathLayout {
        match self {
            Self::Sequence(items) => MathLayout::horizontal(items.iter().map(Self::layout)),
            Self::Text(text) => MathLayout::text(text.clone()),
            Self::Fraction(numerator, denominator) => {
                MathLayout::fraction(numerator.layout(), denominator.layout())
            }
            Self::Root(index, radicand) => {
                let radical = MathLayout::horizontal([MathLayout::text("√"), radicand.layout()]);
                match index {
                    Some(index) => {
                        let compact = index.compact();
                        match map_script(&compact, true) {
                            Some(script) => {
                                MathLayout::horizontal([MathLayout::text(script), radical])
                            }
                            None => MathLayout::horizontal([
                                MathLayout::scripts(
                                    MathLayout::text(""),
                                    Some(index.layout()),
                                    None,
                                ),
                                radical,
                            ]),
                        }
                    }
                    None => radical,
                }
            }
            Self::Scripts {
                base,
                superscript,
                subscript,
            } => {
                let compact_superscript = superscript
                    .as_deref()
                    .map(Self::compact)
                    .map(|text| map_script(&text, true));
                let compact_subscript = subscript
                    .as_deref()
                    .map(Self::compact)
                    .map(|text| map_script(&text, false));
                let scripts_fit_inline = compact_superscript.as_ref().is_none_or(Option::is_some)
                    && compact_subscript.as_ref().is_none_or(Option::is_some);
                if scripts_fit_inline {
                    let mut scripts = String::new();
                    if let Some(Some(subscript)) = compact_subscript {
                        scripts.push_str(&subscript);
                    }
                    if let Some(Some(superscript)) = compact_superscript {
                        scripts.push_str(&superscript);
                    }
                    MathLayout::horizontal([base.layout(), MathLayout::text(scripts)])
                } else {
                    MathLayout::scripts(
                        base.layout(),
                        superscript.as_deref().map(Self::layout),
                        subscript.as_deref().map(Self::layout),
                    )
                }
            }
            Self::Matrix { rows, delimiters } => MathLayout::matrix(rows, *delimiters),
        }
    }
}

fn compact_group(expr: &Expr) -> String {
    let rendered = expr.compact();
    if matches!(
        expr,
        Expr::Text(_) | Expr::Scripts { .. } | Expr::Root(_, _)
    ) {
        rendered
    } else {
        format!("({rendered})")
    }
}

fn superscript_or_group(text: &str) -> String {
    map_script(text, true).unwrap_or_else(|| format!("^({text})"))
}

fn subscript_or_group(text: &str) -> String {
    map_script(text, false).unwrap_or_else(|| format!("_({text})"))
}

fn map_script(text: &str, superscript: bool) -> Option<String> {
    text.chars()
        .map(|ch| {
            let mapped = if superscript {
                match ch {
                    '0' => '⁰',
                    '1' => '¹',
                    '2' => '²',
                    '3' => '³',
                    '4' => '⁴',
                    '5' => '⁵',
                    '6' => '⁶',
                    '7' => '⁷',
                    '8' => '⁸',
                    '9' => '⁹',
                    '+' => '⁺',
                    '-' => '⁻',
                    '=' => '⁼',
                    '(' => '⁽',
                    ')' => '⁾',
                    'n' => 'ⁿ',
                    'i' => 'ⁱ',
                    _ => return None,
                }
            } else {
                match ch {
                    '0' => '₀',
                    '1' => '₁',
                    '2' => '₂',
                    '3' => '₃',
                    '4' => '₄',
                    '5' => '₅',
                    '6' => '₆',
                    '7' => '₇',
                    '8' => '₈',
                    '9' => '₉',
                    '+' => '₊',
                    '-' => '₋',
                    '=' => '₌',
                    '(' => '₍',
                    ')' => '₎',
                    'a' => 'ₐ',
                    'e' => 'ₑ',
                    'h' => 'ₕ',
                    'i' => 'ᵢ',
                    'j' => 'ⱼ',
                    'k' => 'ₖ',
                    'l' => 'ₗ',
                    'm' => 'ₘ',
                    'n' => 'ₙ',
                    'o' => 'ₒ',
                    'p' => 'ₚ',
                    'r' => 'ᵣ',
                    's' => 'ₛ',
                    't' => 'ₜ',
                    'u' => 'ᵤ',
                    'v' => 'ᵥ',
                    'x' => 'ₓ',
                    _ => return None,
                }
            };
            Some(mapped)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MathLayout {
    pub(super) lines: Vec<String>,
    baseline: usize,
}

impl MathLayout {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        let lines = text.split('\n').map(ToString::to_string).collect();
        Self { lines, baseline: 0 }
    }

    fn width(&self) -> usize {
        self.lines
            .iter()
            .map(|line| line.width())
            .max()
            .unwrap_or(0)
    }

    fn horizontal(items: impl IntoIterator<Item = Self>) -> Self {
        let items: Vec<Self> = items.into_iter().collect();
        if items.is_empty() {
            return Self::text("");
        }
        let above = items.iter().map(|item| item.baseline).max().unwrap_or(0);
        let below = items
            .iter()
            .map(|item| item.lines.len().saturating_sub(item.baseline + 1))
            .max()
            .unwrap_or(0);
        let height = above + 1 + below;
        let mut lines = vec![String::new(); height];
        for item in items {
            let width = item.width();
            let offset = above - item.baseline;
            for (row, line) in lines.iter_mut().enumerate() {
                if let Some(content) = row.checked_sub(offset).and_then(|r| item.lines.get(r)) {
                    line.push_str(&pad_right(content, width));
                } else {
                    line.push_str(&" ".repeat(width));
                }
            }
        }
        Self {
            lines,
            baseline: above,
        }
    }

    fn fraction(numerator: Self, denominator: Self) -> Self {
        let width = numerator.width().max(denominator.width()).max(1) + 2;
        let mut lines = numerator
            .lines
            .iter()
            .map(|line| center(line, width))
            .collect::<Vec<_>>();
        lines.push("─".repeat(width));
        let baseline = lines.len() - 1;
        lines.extend(denominator.lines.iter().map(|line| center(line, width)));
        Self { lines, baseline }
    }

    fn scripts(base: Self, superscript: Option<Self>, subscript: Option<Self>) -> Self {
        if superscript.is_none() && subscript.is_none() {
            return base;
        }
        let script_width = superscript
            .as_ref()
            .map(Self::width)
            .unwrap_or(0)
            .max(subscript.as_ref().map(Self::width).unwrap_or(0));
        let superscript_height = superscript.as_ref().map(|s| s.lines.len()).unwrap_or(0);
        let base_width = base.width();
        let mut lines = Vec::new();
        if let Some(superscript) = superscript {
            for line in superscript.lines {
                lines.push(format!("{}{line}", " ".repeat(base_width)));
            }
        }
        let baseline = superscript_height + base.baseline;
        for (index, line) in base.lines.into_iter().enumerate() {
            let mut combined = pad_right(&line, base_width);
            if index == base.baseline {
                combined.push_str(&" ".repeat(script_width));
            }
            lines.push(combined);
        }
        if let Some(subscript) = subscript {
            for line in subscript.lines {
                lines.push(format!("{}{line}", " ".repeat(base_width)));
            }
        }
        Self { lines, baseline }
    }

    fn matrix(rows: &[Vec<Expr>], delimiters: MatrixDelimiters) -> Self {
        if rows.is_empty() {
            return Self::text("");
        }
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0usize; columns];
        let rendered: Vec<Vec<String>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .enumerate()
                    .map(|(column, cell)| {
                        let text = cell.compact();
                        widths[column] = widths[column].max(text.width());
                        text
                    })
                    .collect()
            })
            .collect();
        let height = rendered.len();
        let (left, right) = delimiters.glyphs(height);
        let lines = rendered
            .into_iter()
            .enumerate()
            .map(|(row_index, row)| {
                let cells = (0..columns)
                    .map(|column| {
                        center(
                            row.get(column).map(String::as_str).unwrap_or(""),
                            widths[column],
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("  ");
                format!("{} {cells} {}", left[row_index], right[row_index])
            })
            .collect();
        Self {
            lines,
            baseline: height / 2,
        }
    }
}

impl MatrixDelimiters {
    fn compact_pair(self) -> (&'static str, &'static str) {
        match self {
            Self::None => ("", ""),
            Self::Parentheses => ("(", ")"),
            Self::Brackets => ("[", "]"),
            Self::Braces => ("{", "}"),
            Self::LeftBrace => ("{", ""),
            Self::Bars => ("|", "|"),
            Self::DoubleBars => ("‖", "‖"),
        }
    }

    fn glyphs(self, height: usize) -> (Vec<&'static str>, Vec<&'static str>) {
        let repeated = |glyph| vec![glyph; height];
        if height <= 1 {
            let (left, right) = self.compact_pair();
            return (repeated(left), repeated(right));
        }
        match self {
            Self::None => (repeated(""), repeated("")),
            Self::Parentheses => {
                let mut left = repeated("⎜");
                let mut right = repeated("⎟");
                left[0] = "⎛";
                right[0] = "⎞";
                left[height - 1] = "⎝";
                right[height - 1] = "⎠";
                (left, right)
            }
            Self::Brackets => {
                let mut left = repeated("⎢");
                let mut right = repeated("⎥");
                left[0] = "⎡";
                right[0] = "⎤";
                left[height - 1] = "⎣";
                right[height - 1] = "⎦";
                (left, right)
            }
            Self::Braces => {
                let mut left = repeated("⎪");
                let mut right = repeated("⎪");
                left[0] = "⎧";
                right[0] = "⎫";
                left[height / 2] = "⎨";
                right[height / 2] = "⎬";
                left[height - 1] = "⎩";
                right[height - 1] = "⎭";
                (left, right)
            }
            Self::LeftBrace => {
                let mut left = repeated("⎪");
                left[0] = "⎧";
                left[height / 2] = "⎨";
                left[height - 1] = "⎩";
                (left, repeated(""))
            }
            Self::Bars => (repeated("│"), repeated("│")),
            Self::DoubleBars => (repeated("‖"), repeated("‖")),
        }
    }
}

fn center(text: &str, width: usize) -> String {
    let padding = width.saturating_sub(text.width());
    let left = padding / 2;
    let right = padding - left;
    format!("{}{text}{}", " ".repeat(left), " ".repeat(right))
}

fn pad_right(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}
