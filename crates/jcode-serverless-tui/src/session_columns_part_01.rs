// Purpose: Format client provenance, runtime version pairs, token counts, costs and quota hours.
// Invariants: Use semantic version precedence, bound parsed counters and leave unknown token splits unresolved.
// Outbound module/file tree:
// crates/jcode-serverless-tui/src/session_columns_part_01.rs
// ├── crates/jcode-serverless-tui/src/session_columns.rs
// ├── crates/jcode-serverless-tui/src/widgets.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: ratatui [runtime]
// ├── external: semver [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless-tui/src/session_columns_part_01.rs
// ├── crates/jcode-serverless-tui/src/session_columns.rs
// └── crates/jcode-serverless-tui/src/session_columns_part_02.rs
use super::*;

/// Self-reported build provenance carried as semver build metadata on the
/// client version: `release.<hash>`, `<hash>` (clean source), `<hash>.dirty`.
/// Display only. A modified client can claim anything.
pub(super) fn build_label(client_version: Option<&str>) -> String {
    let Some(raw) = client_version else {
        return "-".into();
    };
    let Some((_, meta)) = raw.split_once('+') else {
        return "?".into();
    };
    let parts: Vec<&str> = meta
        .split('.')
        .filter(|p| !FLAGS.iter().any(|(y, n)| p == y || p == n))
        .collect();
    let short = |h: &str| h.chars().take(7).collect::<String>();
    match parts.as_slice() {
        ["release", hash] => format!("rel {}", short(hash)),
        [hash, "dirty"] => format!("mod {}", short(hash)),
        [hash] if !hash.is_empty() => format!("src {}", short(hash)),
        _ => "?".into(),
    }
}

/// Client flags appended to provenance metadata (see `jcode_build_meta`).
/// Each flag is always sent as a positive or negative marker.
const FLAGS: [(&str, &str); 2] = [("main", "branch"), ("au", "noau")];

/// `yes`/`no` for a client flag, `-` when unknown (no client version, or an
/// older client that predates flag reporting).
pub(super) fn client_flag(client_version: Option<&str>, flag: &str) -> &'static str {
    let Some((_, meta)) = client_version.and_then(|v| v.split_once('+')) else {
        return "-";
    };
    let parts: Vec<&str> = meta.split('.').collect();
    if flag == "main" && parts.contains(&"dirty") {
        // Uncommitted changes: not an unmodified main build.
        return "no";
    }
    let negative = FLAGS
        .iter()
        .find(|(y, _)| *y == flag)
        .map_or("", |(_, n)| n);
    if parts.contains(&flag) {
        "yes"
    } else if parts.contains(&negative) {
        "no"
    } else if flag == "main" && parts.first() == Some(&"release") {
        // Release builds always come from main.
        "yes"
    } else {
        // Older clients that predate flag reporting.
        "?"
    }
}

pub(super) fn flag_color(value: &str) -> ratatui::style::Color {
    match value {
        "yes" => GOOD,
        "no" => WARN,
        _ => MUTED,
    }
}

pub(super) fn build_color(label: &str) -> ratatui::style::Color {
    if label.starts_with("rel ") {
        GOOD
    } else if label.starts_with("src ") {
        ACCENT
    } else if label.starts_with("mod ") {
        WARN
    } else {
        MUTED
    }
}

#[test]
fn build_labels_classify_self_reported_provenance() {
    assert_eq!(build_label(None), "-");
    assert_eq!(build_label(Some("1.5.0")), "?");
    assert_eq!(build_label(Some("1.6.0+release.93e856519")), "rel 93e8565");
    assert_eq!(build_label(Some("1.6.0+93e856519")), "src 93e8565");
    assert_eq!(build_label(Some("1.6.0+93e856519.dirty")), "mod 93e8565");
    assert_eq!(build_color("mod 93e8565"), WARN);
    assert_eq!(build_color("?"), MUTED);
    assert_eq!(build_label(Some("1.6.0+93e856519.main.au")), "src 93e8565");
    assert_eq!(client_flag(Some("1.6.0+93e856519.main.au"), "main"), "yes");
    assert_eq!(client_flag(Some("1.6.0+93e856519.main.noau"), "au"), "no");
    assert_eq!(client_flag(Some("1.6.0+93e856519.branch.au"), "main"), "no");
    assert_eq!(
        client_flag(Some("1.6.0+93e856519.dirty.main.au"), "main"),
        "no"
    );
    assert_eq!(client_flag(Some("1.6.0+release.93e8565.au"), "main"), "yes");
    assert_eq!(client_flag(Some("1.6.0+93e856519"), "au"), "?");
    assert_eq!(client_flag(None, "au"), "-");
}

pub(super) fn os_label(raw: &str) -> &str {
    match raw {
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "macOS",
        "freebsd" => "FreeBSD",
        other => other,
    }
}

pub(super) fn freshness(raw: Option<&str>, baseline: Option<&str>) -> ratatui::style::Color {
    let parse = |s: Option<&str>| {
        s.and_then(semver_label).and_then(|v| {
            let Ok(version) = semver::Version::parse(v) else {
                return None;
            };
            Some(version)
        })
    };
    let (Some(version), Some(stable)) = (parse(raw), parse(baseline)) else {
        return MUTED;
    };
    if !stable.pre.is_empty() {
        return MUTED;
    }
    // Green when at or ahead of the latest release at the time, then yellow,
    // orange, red as the client falls further behind.
    if version.cmp_precedence(&stable) != std::cmp::Ordering::Less {
        return GOOD;
    }
    let minors_behind = if version.major < stable.major {
        u64::MAX
    } else {
        stable.minor.saturating_sub(version.minor)
    };
    match minors_behind {
        0 => WARN,
        1 => ratatui::style::Color::Rgb(255, 150, 90),
        _ => BAD,
    }
}

/// Newest stable release any session observed, used when a session's own
/// baseline is unknown (gateway had no fresh release info at the time).
pub(super) fn newest_baseline(snap: &GatewayStatusSnapshot) -> Option<&str> {
    snap.session_usage
        .iter()
        .filter_map(|u| u.stable_version_at_use.as_deref())
        .max_by_key(|v| {
            semver_label(v).and_then(|v| {
                let Ok(version) = semver::Version::parse(v) else {
                    return None;
                };
                Some(version)
            })
        })
}

#[test]
fn freshness_uses_release_at_acceptance_not_lexical_order_or_build_metadata() {
    for (version, color) in [
        ("1.10.0+build", GOOD),
        ("1.10.1", GOOD),
        ("1.9.3", ratatui::style::Color::Rgb(255, 150, 90)),
        ("1.8.0", BAD),
        ("0.99.0", BAD),
        ("1.11.0-dev", GOOD),
        ("1.10.0-rc.1", WARN),
        ("012345abc", MUTED),
    ] {
        assert_eq!(freshness(Some(version), Some("1.10.0")), color);
    }
    assert_eq!(freshness(Some("1.0.0"), None), MUTED);
}

pub(super) fn version_pair(runtime: Option<&str>, client: Option<&str>, width: usize) -> String {
    let (r, c) = (
        runtime.and_then(semver_label).unwrap_or("-"),
        client.and_then(semver_label).unwrap_or("-"),
    );
    let budget = width.saturating_sub(1);
    let left = budget
        .saturating_sub(c.width().min(budget / 2))
        .min(r.width());
    format!("{}/{}", clip_str(r, left), clip_str(c, budget - left))
}

#[test]
fn paired_versions_keep_order_and_unknowns() {
    assert_eq!(
        version_pair(Some("v1.4.0"), Some("v1.5.0"), 19),
        "1.4.0/1.5.0"
    );
    assert_eq!(version_pair(None, Some("1.5.0"), 19), "-/1.5.0");
    assert_eq!(version_pair(Some("ba4233477"), None, 19), "-/-");
    assert_eq!(version_pair(None, None, 19), "-/-");
    assert_eq!(
        version_pair(Some("1.5.0-preview.12"), Some("1.4.0"), 12),
        "1.5.0…/1.4.0"
    );
}

#[test]
fn accounting_values_use_distinct_colors_and_unknowns_stay_neutral() {
    let draw = |tokens, cost| {
        Columns::new(120).row(
            "-",
            [
                "ok", "", "", tokens, cost, "", "", "", "", "", "", "", "", "", "", "", "", "", "",
                "",
            ],
            120,
            false,
            GOOD,
            MUTED,
            MUTED,
            None,
            [MUTED; 2],
        )
    };
    let line = draw("12K↑ 840↓", "$0.083");
    for (value, color) in [("12K↑", BAD), ("840↓", BAD), ("$0.083", BAD)] {
        assert!(
            line.spans
                .iter()
                .any(|sp| sp.content == value && sp.style.fg == Some(color))
        );
    }
    let line = draw("?↑ 0↓", "-");
    for value in ["?↑", "-"] {
        assert!(
            line.spans
                .iter()
                .any(|sp| sp.content == value && sp.style.fg == Some(MUTED))
        );
    }
}

/// Decimal units with at most three significant digits; carry 1000K into 1M.
fn compact_tokens(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    let n = u128::from(n);
    let mut scale = 1000u128;
    for suffix in ["K", "M", "B", "T", "P", "E"] {
        let whole = (n + scale / 2) / scale;
        if whole < 1000 {
            let tenths = (n * 10 + scale / 2) / scale;
            return if tenths < 1000 && !tenths.is_multiple_of(10) {
                format!("{}.{}{suffix}", tenths / 10, tenths % 10)
            } else {
                format!("{whole}{suffix}")
            };
        }
        scale *= 1000;
    }
    unreachable!("u64 fits in exa units")
}

/// Heat thresholds (light, moderate, heavy). Output is far smaller than input
/// for agent sessions, so it gets its own scale.
pub(super) const INPUT_STEPS: [u64; 2] = [100_000, 1_000_000];
pub(super) const OUTPUT_STEPS: [u64; 2] = [2_000, 20_000];

/// Parse a compact token count such as `12.3K↑` back into an approximate value.
fn parse_compact_tokens(text: &str) -> Option<u64> {
    let t = text.trim_end_matches(['↑', '↓']).trim_end_matches(" total");
    let (num, mult) = match t.chars().last()? {
        'K' => (&t[..t.len() - 1], 1e3),
        'M' => (&t[..t.len() - 1], 1e6),
        'B' => (&t[..t.len() - 1], 1e9),
        'T' => (&t[..t.len() - 1], 1e12),
        'E' => (&t[..t.len() - 1], 1e18),
        _ => (t, 1.0),
    };
    let Ok(n) = num.parse::<f64>() else {
        return None;
    };
    let scaled = n * mult;
    // Unknown/malformed counters render as unknown, never as zero or a saturated value.
    (n >= 0.0 && scaled.is_finite() && scaled < u64::MAX as f64).then_some(scaled as u64)
}

/// Token cells are colored by volume: red (low), yellow, green (high).
pub(super) fn token_volume_color(text: &str, steps: [u64; 2]) -> ratatui::style::Color {
    match parse_compact_tokens(text) {
        None => MUTED,
        Some(n) if n < steps[0] => BAD,
        Some(n) if n < steps[1] => WARN,
        Some(_) => GOOD,
    }
}

/// Cost cells follow the same convention as tokens: more usage is greener.
pub(super) fn cost_volume_color(text: &str) -> ratatui::style::Color {
    match text
        .trim_start_matches('<')
        .trim_start_matches('$')
        .parse::<f64>()
    {
        Ok(n) if n < 0.10 => BAD,
        Ok(n) if n < 1.0 => WARN,
        Ok(_) => GOOD,
        Err(_) => MUTED,
    }
}

#[test]
fn token_cells_heat_by_volume() {
    assert_eq!(token_volume_color("?↑", INPUT_STEPS), MUTED);
    assert_eq!(token_volume_color("20.5K↑", INPUT_STEPS), BAD);
    assert_eq!(token_volume_color("485K↑", INPUT_STEPS), WARN);
    assert_eq!(token_volume_color("3.5M↑", INPUT_STEPS), GOOD);
    assert_eq!(token_volume_color("15↓", OUTPUT_STEPS), BAD);
    assert_eq!(token_volume_color("61.2K↓", OUTPUT_STEPS), GOOD);
    assert_eq!(token_volume_color("20.5K total", INPUT_STEPS), BAD);
    assert_eq!(cost_volume_color("$0.025"), BAD);
    assert_eq!(cost_volume_color("<$0.001"), BAD);
    assert_eq!(cost_volume_color("$0.581"), WARN);
    assert_eq!(cost_volume_color("$10.67"), GOOD);
}

pub(super) fn token_pair(input: Option<u64>, output: Option<u64>, total: Option<u64>) -> String {
    if input.is_none() && output.is_none() {
        return total
            .map(|n| format!("{} total", compact_tokens(n)))
            .unwrap_or_else(|| "-".into());
    }
    let side = |n: Option<u64>| n.map(compact_tokens).unwrap_or_else(|| "?".into());
    format!("{}↑ {}↓", side(input), side(output))
}

#[test]
fn token_pairs_use_decimal_units_and_never_guess_a_split() {
    for (n, text) in [
        (0, "0"),
        (999, "999"),
        (1000, "1K"),
        (12_345, "12.3K"),
        (999_499, "999K"),
        (999_500, "1M"),
        (1_250_000, "1.3M"),
        (2_000_000_000, "2B"),
        (u64::MAX, "18.4E"),
    ] {
        assert_eq!(compact_tokens(n), text);
    }
    assert_eq!(token_pair(Some(0), None, None), "0↑ ?↓");
    assert_eq!(token_pair(None, None, Some(1200)), "1.2K total");
}

pub(super) fn cost(n: f64) -> String {
    if !n.is_finite() || n < 0.0 {
        return "-".into();
    }
    if n > 0.0 && n < 0.001 {
        return "<$0.001".into();
    }
    if n < 1.0 && n > 0.0 {
        format!("${n:.3}")
    } else {
        format!("${n:.2}")
    }
}

pub(super) fn quota_hours(seconds: u64) -> String {
    if seconds == 0 {
        return "0h".into();
    }
    if seconds < 360 {
        return "<0.1h".into();
    }
    let tenths = seconds / 360;
    if tenths.is_multiple_of(10) {
        format!("{}h", tenths / 10)
    } else {
        format!("{}.{}h", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod token_counter_bounds_tests {
    use super::*;
    #[test]
    fn invalid_counters_do_not_become_zero_or_saturated_volume() {
        for value in ["NaN", "inf", "-1", "1e300E", "garbage", ""] {
            assert_eq!(parse_compact_tokens(value), None, "{value}");
        }
        assert_eq!(parse_compact_tokens("1.5K"), Some(1500));
        assert_eq!(parse_compact_tokens("0"), Some(0));
    }
}
