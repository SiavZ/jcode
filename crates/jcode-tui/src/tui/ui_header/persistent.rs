// Purpose: Build the product, server, client, model and version rows.
// Invariants: Show versions only for the sides that report one, and add build hashes only if they differ.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/model_names.rs
// ├── crates/jcode-tui/src/tui/ui_header/provider_label.rs
// └── crates/jcode-tui/src/tui/ui_status.rs
use super::capitalize;
#[cfg(test)]
use super::fit_header_lines;
use super::model_names::header_model_display_name;
use super::provider_label::{ActiveCredentialOverrides, header_provider_label};
use crate::auth::AuthStatus;
use crate::tui::color_support::rgb;
use crate::tui::connection_type_icon;
use crate::tui::ui::{TuiState, dim_color, header_name_color, is_running_stable_release, semver};
use ratatui::prelude::*;

pub(super) fn product_header_line(is_canary: bool, status_items: &[&str]) -> Line<'static> {
    let mut spans = vec![Span::styled(
        "jcode",
        Style::default().fg(header_name_color()).bold(),
    )];
    if is_canary {
        spans.push(Span::styled(" self-dev", Style::default().fg(dim_color())));
    }
    if !status_items.is_empty() {
        spans.push(Span::styled(
            format!(" · {}", status_items.join(" · ")),
            Style::default().fg(dim_color()),
        ));
    }
    Line::from(spans).alignment(Alignment::Left)
}

pub(super) fn client_header_text(name: &str, icon: &str, connection: Option<&str>) -> String {
    match connection {
        Some(conn) => format!("client: {} {} {}", capitalize(name), icon, conn),
        None => format!("client: {} {}", capitalize(name), icon),
    }
}

/// Versions belong to their respective endpoints, not necessarily this build.
pub(super) fn endpoint_line(
    text: String,
    version: Option<&str>,
    peer: Option<&str>,
    width: u16,
) -> Line<'static> {
    let dim = Style::default().fg(dim_color());
    let mut line = Line::from(Span::styled(text, dim)).alignment(Alignment::Left);
    if let Some(version) = version {
        let mismatch = peer.is_some_and(|other| other.trim() != version.trim());
        let include_hash = mismatch
            && peer.is_some_and(|other| {
                compact_version_label(other) == compact_version_label(version)
            });
        let suffix = Span::styled(
            format!(" · {}", header_version_label(version, include_hash)),
            if mismatch {
                dim.fg(rgb(255, 200, 100))
            } else {
                dim
            },
        );
        if line.width() + suffix.width() < usize::from(width) {
            line.spans.push(suffix);
        }
    }
    line
}

fn model_header_span(model: String) -> Span<'static> {
    Span::styled(model, Style::default().fg(rgb(255, 150, 200)).bold())
}

pub(super) fn model_is_placeholder(model: &str) -> bool {
    let trimmed = model.trim();
    trimmed.is_empty()
        || trimmed == "connected"
        || trimmed.ends_with('…')
        || trimmed.starts_with("connecting")
}

/// Shared model chrome. Read-only replays show the route but cannot switch it.
pub(super) fn model_header_line(
    nice_model: &str,
    provider_label: &str,
    upstream: Option<&str>,
    width: usize,
    switchable: bool,
) -> Line<'static> {
    use unicode_width::UnicodeWidthStr;
    let mut spans = Vec::new();
    let mut used = nice_model.width();
    let budget = width.saturating_sub(4);
    if switchable && !nice_model.is_empty() {
        let hint = "/model to switch · ";
        if used + hint.width() <= budget {
            used += hint.width();
            spans.push(Span::styled(hint, Style::default().fg(dim_color())));
        }
    }
    if !provider_label.is_empty() {
        let prefix = format!("{provider_label} · ");
        if used + prefix.width() <= budget {
            used += prefix.width();
            spans.push(Span::styled(prefix, Style::default().fg(dim_color())));
        }
    }
    spans.push(model_header_span(nice_model.to_owned()));
    if let Some(upstream) = upstream {
        let suffix = format!(" via {upstream}");
        if used + suffix.width() <= budget {
            spans.push(Span::styled(suffix, Style::default().fg(dim_color())));
        }
    }
    Line::from(spans).alignment(Alignment::Left)
}

pub(super) fn standalone_version_line() -> Line<'static> {
    let text = if is_running_stable_release() {
        let tag = jcode_build_meta::git_tag();
        if tag.is_empty() || tag.contains('-') {
            format!("{} · release", semver())
        } else {
            format!("{} · release {}", semver(), tag)
        }
    } else {
        semver().to_string()
    };
    Line::from(Span::styled(text, Style::default().fg(dim_color()))).alignment(Alignment::Left)
}

/// Compact form of a full build version string: `v0.25.19-dev (abc1234, dirty)`
/// becomes `v0.25.19-dev`. Used for the per-line server/client version labels.
pub(super) fn compact_version_label(version: &str) -> String {
    let trimmed = version.trim();
    match trimmed.split_once(" (") {
        Some((head, _)) => head.trim().to_string(),
        None => trimmed.to_string(),
    }
}

/// Version label for a `server:`/`client:` header line. Normally compact
/// (semver only); keeps the git-hash suffix when the two sides share a semver
/// but differ by build, so the mismatch is still visible at a glance.
fn header_version_label(version: &str, include_hash: bool) -> String {
    if include_hash {
        version.trim().to_string()
    } else {
        compact_version_label(version)
    }
}

#[cfg(test)]
pub(in crate::tui::ui) fn build_persistent_header(
    app: &dyn TuiState,
    width: u16,
) -> Vec<Line<'static>> {
    let auth = app.auth_status();
    let active = ActiveCredentialOverrides::from_app(app);
    fit_header_lines(
        build_persistent_header_with_auth(app, width, &auth, active),
        width,
    )
}

pub(super) fn build_persistent_header_with_auth(
    app: &dyn TuiState,
    width: u16,
    auth: &AuthStatus,
    active: ActiveCredentialOverrides,
) -> Vec<Line<'static>> {
    let model = app.provider_model();
    let session_name = app.session_display_name().unwrap_or_default();
    let server_name = app.server_display_name();
    // The client line is identified by its session name, so show that name's
    // icon (e.g. "ram" -> 🐏). Previously a remote http/ws connection icon
    // (🌐/🔌) replaced it entirely, which hid the name icon for every remote
    // client. Keep the connection icon as a separate trailing hint instead.
    let icon = crate::id::session_icon(&session_name);
    let connection_icon = connection_type_icon(app.connection_type().as_deref());
    let nice_model = header_model_display_name(&model, &app.provider_name());
    let align = Alignment::Left;
    let mut lines: Vec<Line> = Vec::new();
    let w = width as usize;

    let is_canary = app.is_canary();
    let is_remote = app.is_remote_mode();
    let server_update = app.server_update_available() == Some(true);
    let client_update = app.client_update_available();
    let mut status_items: Vec<&str> = Vec::new();
    if app.is_replay() {
        status_items.push("replay");
    } else if is_remote {
        status_items.push("client");
    }
    if server_update {
        status_items.push("srv↑");
    }
    if client_update {
        status_items.push("cli↑");
    }
    if let Some(badge) = crate::perf::profile().tier.badge() {
        status_items.push(badge);
    }

    // Labeled versions for the `server:` / `client:` lines. Lots of users run
    // mismatched client/server binaries, so both lines carry their own version
    // label (and highlight on mismatch) instead of relying on the single
    // ambiguous version line at the bottom.
    let server_version_full = app.server_display_version();
    let client_version_full = server_name
        .as_ref()
        .map(|_| jcode_build_meta::version().to_string());

    // First line: `jcode` (+ `self-dev` when running a dev/canary build),
    // followed by any remaining status badges rendered dimly.
    {
        lines.push(product_header_line(is_canary, &status_items));
    }

    if let Some(server_name) = server_name.as_deref() {
        let server_icon = app.server_display_icon().unwrap_or_default();
        let server_text = if server_icon.is_empty() {
            format!("server: {}", capitalize(server_name))
        } else {
            format!("server: {} {}", capitalize(server_name), server_icon)
        };
        lines.push(endpoint_line(
            server_text,
            server_version_full.as_deref(),
            client_version_full.as_deref(),
            width,
        ));
    }

    if !session_name.is_empty() {
        lines.push(endpoint_line(
            client_header_text(&session_name, icon, connection_icon),
            client_version_full.as_deref(),
            server_version_full.as_deref(),
            width,
        ));
    } else if is_remote && server_name.is_some() && app.remote_startup_phase_active() {
        // The session name arrives with the server's History event. Hold the
        // row now so the header does not grow by a line (and shove the whole
        // layout down) when it lands a few dozen milliseconds later.
        lines.push(
            Line::from(Span::styled(
                "client: connecting…".to_string(),
                Style::default().fg(dim_color()),
            ))
            .alignment(align),
        );
    } else if server_name.is_none() {
        lines.push(
            Line::from(Span::styled(
                "JCode".to_string(),
                Style::default().fg(header_name_color()),
            ))
            .alignment(align),
        );
    }

    // Single model line: dim active-route method on the left, styled model
    // name in the middle, dim upstream/hint detail after. This used to be a
    // second, unstyled line in the secondary header duplicating the model name.
    let model_is_placeholder = model_is_placeholder(&model);
    let provider_label = if model_is_placeholder {
        String::new()
    } else {
        let name = app.provider_name();
        if name.eq_ignore_ascii_case("serverless") {
            let family = crate::provider::provider_for_model(&model).unwrap_or("serverless");
            match jcode_provider_core::parse_provider_hint(family).and_then(|p| active.get(p)) {
                Some(crate::auth::ActiveCredential::OAuth) => format!("oauth:{family}"),
                Some(crate::auth::ActiveCredential::ApiKey) => format!("api-key:{family}"),
                None => family.to_owned(),
            }
        } else {
            header_provider_label(&name, auth, active)
        }
    };
    let upstream = if model_is_placeholder {
        None
    } else {
        app.upstream_provider()
    };
    if !nice_model.is_empty() {
        lines.push(model_header_line(
            &nice_model,
            &provider_label,
            upstream.as_deref(),
            w,
            !model_is_placeholder,
        ));
    }

    // When there is no server/client version labeling (standalone mode),
    // still surface the running version on the jcode line's own row.
    if client_version_full.is_none() {
        lines.push(standalone_version_line());
    }

    lines
}
