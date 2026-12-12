// Purpose: Preserve the session columns implementation in bounded source parts.
//! One row per session, with the accounting columns kept visible on small terminals.
use super::*;
use unicode_width::UnicodeWidthStr;

pub(super) fn account_age(now: u64, created: Option<u64>) -> String {
    match created
        .filter(|&t| t > 0)
        .and_then(|t| now.checked_sub(t))
        .map(|s| s / 86400)
    {
        None => "-".into(),
        Some(0) => "<1d".into(),
        Some(days) if days >= 1000 => format!("{}y", days / 365),
        Some(days) => format!("{days}d"),
    }
}

/// Color for a tenant email/age label: red for brand-new accounts, warming
/// through orange and yellow to green as the account matures.
/// Newest flagship generation per big-three vendor as (prefix, major, minor).
/// Bump these when a new generation ships.
const LATEST_MODEL_VERSIONS: [(&str, u32, u32); 3] =
    [("claude-", 5, 5), ("gpt-", 6, 1), ("gemini-", 4, 0)];

/// Extracts the vendor prefix and (major, minor) version from a model id such
/// as `claude-opus-5-5`, `gpt-6.1-sol`, or `gemini-4-neon-low`.
fn model_version(model: &str) -> Option<(&'static str, u32, u32)> {
    let lower = model.trim().to_ascii_lowercase();
    let lower = lower.rsplit('/').next().unwrap_or(&lower);
    let (prefix, rest) = LATEST_MODEL_VERSIONS
        .iter()
        .find_map(|(p, ..)| lower.strip_prefix(p).map(|r| (*p, r)))?;
    let mut parts = rest.split(['-', '.']);
    // Claude ids put the family first (`opus-5-5`); skip non-numeric words.
    let major = parts
        .by_ref()
        .filter(|t| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()))
        .find_map(|t| {
            let Ok(n) = t.parse::<u32>() else { return None };
            Some(n)
        })?;
    let minor = parts
        .next()
        .and_then(|t| {
            let Ok(n) = t.parse::<u32>() else { return None };
            (n < 100).then_some(n)
        })
        .unwrap_or(0);
    Some((prefix, major, minor))
}

/// Green for the newest generation from Anthropic, OpenAI, or Google, amber
/// for an older generation from those vendors, plain ink otherwise.
pub(super) fn model_color(model: &str) -> ratatui::style::Color {
    let Some((prefix, major, minor)) = model_version(model) else {
        return INK;
    };
    let latest = LATEST_MODEL_VERSIONS
        .iter()
        .find(|(p, ..)| *p == prefix)
        .map(|(_, a, b)| (*a, *b));
    if latest.is_some_and(|l| (major, minor) >= l) {
        GOOD
    } else {
        WARN
    }
}

pub(super) fn age_color(age: &str) -> ratatui::style::Color {
    use ratatui::style::Color;
    let days = match age.trim() {
        "<1d" => 0,
        a if a.ends_with('y') => 365,
        a => match a.strip_suffix('d').and_then(|d| {
            let Ok(n) = d.parse::<u64>() else { return None };
            Some(n)
        }) {
            Some(d) => d,
            None => return INK,
        },
    };
    match days {
        0..=1 => BAD,
        2..=6 => Color::Rgb(255, 150, 90),
        7..=29 => WARN,
        30..=89 => Color::Rgb(180, 220, 110),
        _ => GOOD,
    }
}

/// Closed sessions are gray when they ended normally, red when the last turn
/// failed or prompts were accepted but no turn ever completed.
pub(super) fn is_onboarding_session(
    snap: &GatewayStatusSnapshot,
    tenant: &str,
    session: &str,
) -> bool {
    snap.onboarding
        .iter()
        .any(|o| o.tenant_id == tenant && o.onboarding_sessions.iter().any(|s| s == session))
}

pub(super) fn closed_status_color(
    usage: Option<&jcode_serverless::gateway::SessionUsageSnapshot>,
) -> ratatui::style::Color {
    let Some(u) = usage else { return MUTED };
    let never_answered = u.last_prompt.is_some()
        && u.tokens.is_none()
        && u.input_tokens.is_none()
        && u.output_tokens.is_none();
    if u.last_error.is_some() || never_answered {
        BAD
    } else {
        MUTED
    }
}

const INPUT_COLOR: ratatui::style::Color = INPUT_TINT;
const COST_COLOR: ratatui::style::Color = WARN;
/// Separates model and provider inside the shared route cell.
const ROUTE_SEP: char = '\u{1f}';

struct Columns([usize; 20]);

/// Display order: the runtime kind sits right after session status and the
/// client build provenance, main-branch and auto-update flags right after versions.
const ORDER: [usize; 20] = [
    0, 15, 1, 2, 19, 16, 17, 18, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14,
];

impl Columns {
    fn new(width: usize) -> Self {
        // Keep versions, plan, and prompt on one row at normal terminal sizes.
        let (status, email, versions, plan, dir) = match width {
            148.. => (16, 25, 16, 10, 10),
            110.. => (10, 25, 15, 10, 0),
            86.. => (14, 10, 19, 10, 0),
            72.. => (13, 0, 19, 10, 0),
            _ => (12, 0, 0, 0, 0),
        };
        let os = if width >= 72 { 5 } else { 0 };
        let (hours, sub) = if width >= 180 { (16, 14) } else { (0, 0) };
        let exec = if width >= 150 { 16 } else { 0 };
        let hardware = if width >= 210 { 13 } else { 0 };
        let tokens = if width >= 110 { 11 } else { 13 };
        let runtime = if width >= 200 { 10 } else { 0 };
        let resources = if width >= 150 { 16 } else { 0 };
        let fixed = [
            status, email, versions, tokens, 9, plan, os, dir, hours, sub, exec, hardware, runtime,
        ];
        // The build column only appears when the error preview can spare it.
        let spare = width
            .saturating_sub(fixed.iter().sum::<usize>() + fixed.iter().filter(|&&w| w > 0).count())
            / 3;
        let build = if width >= 200 && spare.min(46) >= runtime + 1 + 12 + 11 {
            11
        } else {
            0
        };
        let fixed = [
            status, email, versions, tokens, 9, plan, os, dir, hours, sub, exec, hardware, runtime,
            build,
        ];
        let gaps = fixed.iter().filter(|&&w| w > 0).count() + 1;
        let free = width.saturating_sub(fixed.iter().sum::<usize>() + gaps);
        // Make room for an error preview without crowding out accounting on small terminals.
        // Main-branch and auto-update flags sit next to the client version.
        let (main, auto) = if width >= 148 { (4, 4) } else { (0, 0) };
        // Runtime, build, and flag columns borrow from the error preview, not the prompt.
        let borrowed = [runtime, build, main, auto, resources]
            .iter()
            .map(|&w| w + usize::from(w > 0))
            .sum::<usize>();
        let free = free + borrowed;
        let error = if width >= 110 {
            (free / 3).clamp(11, 46).saturating_sub(borrowed).max(11)
        } else {
            0
        };
        let free = free - borrowed;
        let free = free.saturating_sub(error + usize::from(error > 0));
        let route = if width >= 110 && free >= 23 {
            (free * 2 / 3).max(14)
        } else {
            free.div_ceil(2)
        }
        .min(44);
        Self([
            status,
            email,
            versions,
            tokens,
            9,
            route,
            free - route,
            plan,
            os,
            dir,
            hours,
            sub,
            exec,
            hardware,
            error,
            runtime,
            build,
            main,
            auto,
            resources,
        ])
    }

    fn accounts(width: usize) -> Self {
        let os = if width >= 84 { 7 } else { 0 };
        let status = if width >= 86 { 13 } else { 0 };
        let quota = if width >= 55 { 16 } else { 12 };
        let sub = if width >= 55 { 12 } else { 8 };
        let hardware = 12;
        let gaps = 3 + usize::from(os > 0) + usize::from(status > 0);
        let email = width
            .saturating_sub(os + status + quota + sub + hardware + gaps)
            .min(45);
        Self([
            status, email, 0, 0, 0, 0, 0, 0, os, 0, quota, sub, 0, hardware, 0, 0, 0, 0, 0, 0,
        ])
    }
    fn environments(width: usize) -> Self {
        let status = if width >= 82 { 14 } else { 0 };
        let versions = if width >= 82 { 20 } else { 0 };
        let dir = if width >= 105 { (width / 6).min(30) } else { 0 };
        let os = 7;
        let runtime = if width >= 82 { 10 } else { 0 };
        let gaps = 2
            + usize::from(status > 0)
            + usize::from(versions > 0)
            + usize::from(dir > 0)
            + usize::from(runtime > 0);
        let free = width.saturating_sub(status + versions + dir + os + runtime + gaps);
        let email = (free / 2).min(36);
        Self([
            status,
            email,
            versions,
            0,
            0,
            0,
            0,
            0,
            os,
            dir,
            0,
            0,
            free - email,
            0,
            0,
            runtime,
            0,
            0,
            0,
            0,
        ])
    }
    fn row(
        &self,
        age: &str,
        cells: [&str; 20],
        width: usize,
        heading: bool,
        color: ratatui::style::Color,
        route_color: ratatui::style::Color,
        hours_color: ratatui::style::Color,
        prompt_count: Option<u64>,
        version_colors: [ratatui::style::Color; 2],
    ) -> Line<'static> {
        let mut spans = Vec::new();
        let show_age = self.0[1] >= 19;
        for i in ORDER {
            let (size, value) = (self.0[i], cells[i]);
            if size == 0 {
                continue;
            }
            if !spans.is_empty() {
                spans.push(s(" ", MUTED));
            }
            if !heading
                && i == 6
                && let Some(n) = prompt_count
            {
                let prefix = clip_str(&format!("{n}>"), size);
                let remaining = size - prefix.width();
                spans.push(bold(
                    prefix,
                    match n {
                        0..=9 => BAD,
                        10..=49 => WARN,
                        _ => GOOD,
                    },
                ));
                if remaining > 0 {
                    let preview = if value == "-" {
                        String::new()
                    } else {
                        clip_str(value, remaining - 1)
                    };
                    let pad = remaining - 1 - preview.width();
                    spans.push(s(" ", MUTED));
                    spans.push(s(preview, INK));
                    spans.push(s(" ".repeat(pad), MUTED));
                }
                continue;
            }
            // Model and provider share one slot as two sub-columns (model gets 3/5).
            if i == 5
                && let Some((model, provider)) = value.split_once(ROUTE_SEP)
            {
                // Providers are short names; models get everything else.
                let provider_w = (size.saturating_sub(1) / 2).min(10);
                let model_w = size.saturating_sub(provider_w + 1);
                for (j, (text, w)) in [(model, model_w), (provider, provider_w)]
                    .into_iter()
                    .enumerate()
                {
                    if j == 1 {
                        if w == 0 {
                            break;
                        }
                        spans.push(s(" ", MUTED));
                    }
                    let text = clip_str(text, w);
                    let pad = w.saturating_sub(text.width());
                    let fg = match (heading, j) {
                        (true, _) => HEADER,
                        _ if text == "-" => MUTED,
                        (false, 0) => model_color(model),
                        _ => route_color,
                    };
                    spans.push(if heading { bold(text, fg) } else { s(text, fg) });
                    if pad != 0 {
                        spans.push(s(" ".repeat(pad), MUTED));
                    }
                }
                continue;
            }
            let size = if i == 1 && show_age { size - 5 } else { size };
            let text = clip_str(value, size);
            let pad = size.saturating_sub(text.width());
            match (heading, i) {
                (true, _) => spans.push(bold(
                    text,
                    match i {
                        3 => INPUT_COLOR,
                        4 => COST_COLOR,
                        _ => HEADER,
                    },
                )),
                (false, 2) if let Some((runtime, client)) = text.split_once('/') => {
                    spans.push(s(runtime, version_colors[0]));
                    spans.push(s("/", MUTED));
                    spans.push(s(client, version_colors[1]));
                }
                (false, 3)
                    if let Some((input, output)) = text.split_once(' ')
                        && input.ends_with('↑') =>
                {
                    spans.push(s(input, token_volume_color(input, INPUT_STEPS)));
                    spans.push(s(" ", MUTED));
                    spans.push(s(output, token_volume_color(output, OUTPUT_STEPS)));
                }
                (false, _) => {
                    let fg = if text == "-" {
                        MUTED
                    } else {
                        match i {
                            0 => color,
                            1 => age_color(age),
                            3 => token_volume_color(value, INPUT_STEPS),
                            4 => cost_volume_color(value),
                            13 => COST_COLOR,
                            16 => build_color(value),
                            17 | 18 => flag_color(value),
                            5 => route_color,
                            7 | 12 => ACCENT,
                            8 => INPUT_COLOR,
                            9 => HEADER,
                            10 => hours_color,
                            11 => match value {
                                "free" => WARN,
                                "plus" | "pro" | "max" | "ultra" | "flagship" => GOOD,
                                _ => ACCENT,
                            },
                            14 => BAD,
                            15 => ACCENT,
                            19 => resource_color(value),
                            _ => INK,
                        }
                    };
                    spans.push(s(text, fg));
                }
            }
            if pad != 0 {
                spans.push(s(" ".repeat(pad), MUTED));
            }
            if i == 1 && show_age {
                let cell = format!(" {:<4}", clip_str(age, 4));
                spans.push(if heading {
                    bold(cell, HEADER)
                } else {
                    s(cell, age_color(age))
                });
            }
        }
        fit_line(spans, width)
    }
}

pub(super) fn semver_label(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let value = raw.strip_prefix('v').unwrap_or(raw);
    if semver::Version::parse(value).is_err() {
        return None;
    }
    Some(value.split_once('+').map_or(value, |(core, _)| core))
}

/// Self-reported build provenance carried as semver build metadata on the
/// client version: `release.<hash>`, `<hash>` (clean source), `<hash>.dirty`.
/// Display only. A modified client can claim anything.
fn build_label(client_version: Option<&str>) -> String {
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
fn client_flag(client_version: Option<&str>, flag: &str) -> &'static str {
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

fn flag_color(value: &str) -> ratatui::style::Color {
    match value {
        "yes" => GOOD,
        "no" => WARN,
        _ => MUTED,
    }
}

include!("session_columns_part_01.rs");

include!("session_columns_part_02.rs");
