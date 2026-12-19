// Purpose: Resolve supported symbols and split matrix bodies into rows and cells.
// Invariants: Respect nested environments, braced groups and escaped separators and return None for unknown symbols.
// Outbound module/file tree:
// crates/jcode-render-core/src/math/syntax.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-render-core/src/math/syntax.rs
// ├── crates/jcode-render-core/src/math.rs
// └── crates/jcode-render-core/src/math/parser.rs
pub(super) fn find_environment_end(
    source: &str,
    body_start: usize,
    name: &str,
) -> Option<(usize, usize)> {
    let begin_marker = format!("\\begin{{{name}}}");
    let end_marker = format!("\\end{{{name}}}");
    let mut search = body_start;
    let mut depth = 1usize;
    while search < source.len() {
        let next_begin = source[search..]
            .find(&begin_marker)
            .map(|offset| search + offset);
        let next_end = source[search..]
            .find(&end_marker)
            .map(|offset| search + offset);
        match (next_begin, next_end) {
            (_, None) => return None,
            (Some(begin), Some(end)) if begin < end => {
                depth += 1;
                search = begin + begin_marker.len();
            }
            (_, Some(end)) => {
                depth -= 1;
                if depth == 0 {
                    return Some((end, end + end_marker.len() - body_start));
                }
                search = end + end_marker.len();
            }
        }
    }
    None
}

pub(super) fn strip_leading_braced_group(source: &str) -> Option<&str> {
    let trimmed = source.trim_start();
    if !trimmed.starts_with('{') {
        return None;
    }
    let mut depth = 0usize;
    for (index, ch) in trimmed.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&trimmed[index + ch.len_utf8()..]);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) fn split_matrix(source: &str) -> Vec<Vec<&str>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut environment_depth = 0usize;
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' if source[pos..].starts_with("\\begin{") => {
                environment_depth += 1;
                if let Some(end) = source[pos..].find('}') {
                    pos += end;
                }
            }
            b'\\' if source[pos..].starts_with("\\end{") => {
                environment_depth = environment_depth.saturating_sub(1);
                if let Some(end) = source[pos..].find('}') {
                    pos += end;
                }
            }
            b'\\' if pos + 1 < bytes.len() && bytes[pos + 1] != b'\\' => {
                pos += 1;
            }
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b'&' if depth == 0 && environment_depth == 0 => {
                row.push(&source[start..pos]);
                start = pos + 1;
            }
            b'\\'
                if depth == 0
                    && environment_depth == 0
                    && pos + 1 < bytes.len()
                    && bytes[pos + 1] == b'\\' =>
            {
                row.push(&source[start..pos]);
                rows.push(row);
                row = Vec::new();
                pos += 1;
                start = pos + 1;
                if source[start..].starts_with('[')
                    && let Some(close) = source[start + 1..].find(']')
                {
                    pos = start + close + 1;
                    start = pos + 1;
                }
            }
            _ => {}
        }
        pos += 1;
    }
    row.push(&source[start..]);
    if rows.is_empty() || row.iter().any(|cell| !cell.trim().is_empty()) {
        rows.push(row);
    }
    rows
}

pub(super) fn command_symbol(command: &str) -> Option<String> {
    let symbol = match command {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "varphi" => "ϕ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "sum" => "∑",
        "prod" => "∏",
        "coprod" => "∐",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "infty" => "∞",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "times" => "×",
        "div" => "÷",
        "cdot" => "·",
        "circ" => "∘",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "star" => "⋆",
        "le" | "leq" => "≤",
        "ge" | "geq" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "sim" => "∼",
        "simeq" => "≃",
        "equiv" => "≡",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "supset" => "⊃",
        "subseteq" => "⊆",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "vdash" => "⊢",
        "models" => "⊨",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "angle" => "∠",
        "degree" => "°",
        "prime" => "′",
        "perp" | "bot" => "⊥",
        "top" => "⊤",
        "parallel" => "∥",
        "mid" => "∣",
        "vert" => "|",
        "Vert" => "‖",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "%" => "%",
        "$" => "$",
        "#" => "#",
        "&" => "&",
        "_" => "_",
        "{" | "lbrace" => "{",
        "}" | "rbrace" => "}",
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "sec" => "sec",
        "csc" => "csc",
        "cot" => "cot",
        "log" => "log",
        "ln" => "ln",
        "exp" => "exp",
        "lim" => "lim",
        "min" => "min",
        "max" => "max",
        "det" => "det",
        "gcd" => "gcd",
        "mod" => "mod",
        _ => return None,
    };
    Some(symbol.to_string())
}
