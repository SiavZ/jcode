// Purpose: Drive review navigation, telemetry consent and approved external credential imports.
// Invariants: Respect rehearsal mode and explicit choices and publish completion only for the selected import work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-base/src/auth/lifecycle.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── external: crossterm [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/onboarding_flow_control/imports.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// └── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
use super::super::onboarding_flow::{ImportReview, SummaryPill};
use super::{App, OnboardingPhase};
use crossterm::event::KeyCode;
use std::time::Instant;

impl App {
    /// Handle a key while the single-screen import list is active.
    /// Returns true if the key was consumed.
    ///
    /// The screen has two modes:
    ///   * Summary: detected logins plus Continue, Import less, and Telemetry
    ///     pills. Arrows/Tab move; Enter/Space commits.
    ///   * Choose (checkbox list): per-login Yes/No rows.
    ///     - Up / Down / k / j -> move the cursor between logins
    ///     - Left / h / y -> choose "Yes" (import) for the highlighted login
    ///     - Right / l / n -> choose "No" (skip) for the highlighted login
    ///     - Space -> toggle the highlighted login between Yes and No
    ///     - Enter -> import every "Yes" login and finish
    pub(super) fn handle_onboarding_import_review_key(&mut self, code: KeyCode) -> bool {
        // `finished` means the user committed the import (so we kick it off
        // outside the borrow).
        let mut finished = false;
        // Set when the user committed a telemetry level, so we persist it
        // outside the review borrow.
        let mut telemetry_choice = None;
        {
            let Some(review) = self.onboarding_import_review_mut() else {
                return false;
            };
            if let Some(settings) = review.telemetry.as_mut() {
                // Telemetry settings sub-page: Continue button on top
                // (focused), then one checkbox per category. Up/Down move,
                // Space/Enter toggle a row, Enter on Continue saves and
                // returns, a/n set all on/off, Esc returns unchanged.
                match code {
                    KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => settings.step(false),
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => settings.step(true),
                    KeyCode::Char('a') | KeyCode::Char('A') => settings.set_all(true),
                    KeyCode::Char('n') | KeyCode::Char('N') => settings.set_all(false),
                    // Left = Yes, Right = No on a category row, like the
                    // "Import less" page.
                    KeyCode::Left
                    | KeyCode::Char('h')
                    | KeyCode::Char('y')
                    | KeyCode::Char('Y')
                        if settings.cursor > 0 =>
                    {
                        settings.checked[settings.cursor - 1] = true
                    }
                    KeyCode::Right | KeyCode::Char('l') if settings.cursor > 0 => {
                        settings.checked[settings.cursor - 1] = false
                    }
                    KeyCode::Esc => review.close_telemetry(),
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        if !settings.toggle() {
                            telemetry_choice = Some(*settings);
                            review.close_telemetry();
                            // Saving returns focus to Continue so the next
                            // Enter moves onboarding forward.
                            review.summary_pill = SummaryPill::Continue;
                            review.continue_focused = true;
                        }
                    }
                    _ => return false,
                }
            } else if !review.choosing {
                // Summary: Continue, Import less, and Telemetry pills.
                // Arrows/Tab move; Enter/Space commits the focused one.
                match code {
                    KeyCode::Left
                    | KeyCode::Up
                    | KeyCode::BackTab
                    | KeyCode::Char('h')
                    | KeyCode::Char('k') => review.summary_step(false),
                    KeyCode::Right
                    | KeyCode::Down
                    | KeyCode::Tab
                    | KeyCode::Char('j')
                    | KeyCode::Char('l') => review.summary_step(true),
                    // c is a direct shortcut into choose mode.
                    KeyCode::Char('c') | KeyCode::Char('C') => review.enter_choose_mode(),
                    // t jumps straight to the telemetry settings page.
                    KeyCode::Char('t') | KeyCode::Char('T') => review.open_telemetry(),
                    // y = "yes, import everything" regardless of pill focus, so
                    // the timeout is never a forced wait.
                    KeyCode::Char('y') | KeyCode::Char('Y') => finished = true,
                    KeyCode::Enter | KeyCode::Char(' ') => match review.summary_pill {
                        SummaryPill::Continue => finished = true,
                        SummaryPill::ImportLess => review.enter_choose_mode(),
                        SummaryPill::Telemetry => review.open_telemetry(),
                    },
                    _ => return false,
                }
            } else {
                match code {
                    KeyCode::Up | KeyCode::Char('k') => review.cursor_up(),
                    KeyCode::Down | KeyCode::Char('j') => review.cursor_down(),
                    // Left = Yes (import), Right = No (skip), for the highlighted row.
                    KeyCode::Left
                    | KeyCode::Char('h')
                    | KeyCode::Char('y')
                    | KeyCode::Char('Y') => review.set_current(true),
                    KeyCode::Right
                    | KeyCode::Char('l')
                    | KeyCode::Char('n')
                    | KeyCode::Char('N') => review.set_current(false),
                    // Space toggles the highlighted row between Yes and No.
                    KeyCode::Char(' ') => review.toggle_current(),
                    // Enter on a login row selects/deselects that row, so
                    // "picking an option" never commits the whole import out
                    // from under the user. Only Enter on the Continue pill
                    // (or `c`) commits.
                    KeyCode::Enter if !review.continue_focused => review.toggle_current(),
                    KeyCode::Enter | KeyCode::Char('c') | KeyCode::Char('C') => finished = true,
                    _ => return false,
                }
            }
        }
        if let Some(level) = telemetry_choice {
            self.onboarding_telemetry_choice_made = true;
            if self.onboarding_sim_active() {
                // A rehearsal must leave this machine's real settings alone.
                self.set_status_notice(format!("{} (rehearsal, not saved)", level.status_label()));
            } else {
                level.persist();
                self.set_status_notice(level.status_label());
            }
            return true;
        }
        if finished {
            self.onboarding_finish_import_review();
        } else {
            self.update_onboarding_import_review_status();
        }
        true
    }

    /// Mutable access to the active import walkthrough, if any.
    fn onboarding_import_review_mut(&mut self) -> Option<&mut ImportReview> {
        match self.onboarding_flow.as_mut()?.phase {
            OnboardingPhase::Login {
                import: Some(ref mut review),
            } => Some(review),
            _ => None,
        }
    }

    /// Whether the import screen's telemetry settings sub-page is currently
    /// showing. Used so Esc means "go back" there rather than "leave
    /// onboarding", and so the import countdown pauses while it is open.
    pub(in crate::tui::app) fn onboarding_telemetry_page_open(&self) -> bool {
        matches!(
            self.onboarding_phase(),
            Some(OnboardingPhase::Login {
                import: Some(review)
            }) if review.telemetry.is_some()
        )
    }

    /// Refresh the status notice to reflect the current import-list selection.
    pub(super) fn update_onboarding_import_review_status(&mut self) {
        if let Some(review) = self.onboarding_import_review_mut() {
            let checked = review.checked_count();
            let total = review.total();
            let secs = review.seconds_remaining();
            let notice = if !review.choosing {
                if review.telemetry.is_some() {
                    "Telemetry settings - arrows move, Space toggles, Enter on Continue saves, Esc goes back".to_string()
                } else {
                    format!(
                        "Found {total} login{} - Enter imports all (auto in {secs}s), or pick \"Import less\"",
                        if total == 1 { "" } else { "s" },
                    )
                }
            } else {
                format!(
                    "Import {checked} of {total} login{} - Enter/Space toggles, arrows move, Continue imports",
                    if total == 1 { "" } else { "s" },
                )
            };
            self.set_status_notice(notice);
        }
    }

    /// The walkthrough is complete: run the import for the approved candidates
    /// (if any), then either advance the flow or wait for the import result.
    pub(super) fn onboarding_finish_import_review(&mut self) {
        // Take the candidates and approved indices out of the phase, then clear
        // the import sub-state so the welcome card stops rendering the prompt.
        let (candidates, approved) = match self.onboarding_import_review_mut() {
            Some(review) => (review.candidates.clone(), review.approved_indices()),
            None => return,
        };
        if let Some(flow) = self.onboarding_flow.as_mut()
            && let OnboardingPhase::Login { ref mut import } = flow.phase
        {
            *import = None;
        }

        if approved.is_empty() {
            // The user declined every detected login. Fall back to manual login
            // so they can still authenticate.
            self.onboarding_import_in_progress = None;
            self.set_status_notice("No logins imported. Press Enter to choose a provider.");
            return;
        }

        // Mark the import as in-flight so the welcome card shows an "Importing
        // your logins..." progress state (not the manual-login recovery copy)
        // until the async LoginCompleted event advances or fails the flow.
        self.onboarding_import_in_progress = Some(Instant::now());
        // Remember the first approved login's provider so a later failure can
        // target the agent repair brief at the right `jcode auth-test --provider`.
        self.onboarding_import_failed_provider = approved
            .first()
            .and_then(|&i| candidates.get(i))
            .and_then(|c| {
                c.telemetry_auth_labels()
                    .first()
                    .map(|(p, _)| p.to_string())
            });
        // Kick off the import on the runtime; the LoginCompleted event advances
        // onboarding and activates the provider.
        self.set_status_notice("Login: importing selected logins...");
        // Grab the runtime handle explicitly: this path is reachable straight
        // from a key handler (Enter/y on the summary screen), and a bare
        // `tokio::spawn` would panic if no runtime is running (tests, exotic
        // embeddings). Failing the import gracefully keeps the liveness
        // guarantee: the user lands on the recovery screen, not a crash.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            self.onboarding_handle_login_failed(Some(
                "The import could not start (no async runtime).".to_string(),
            ));
            return;
        };
        let rehearsal = self.onboarding_sim_active();
        runtime.spawn(async move {
            // Never let an imported source shadow a login jcode already has.
            // Already-connected providers count as imported, so re-running
            // onboarding on a set-up machine continues without a re-sign-in.
            let outcome =
                match crate::external_auth::run_external_auth_import_candidates_preserving_existing(
                    &candidates,
                    &approved,
                )
                .await
                {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        crate::bus::Bus::global().publish(crate::bus::BusEvent::LoginCompleted(
                            crate::bus::LoginCompleted {
                                provider: "auto-import".to_string(),
                                success: false,
                                message: format!("Auto import failed: {}", err),
                            },
                        ));
                        return;
                    }
                };
            // Auto-import bypasses the manual `pending_login` path, so record
            // `auth_success` here for each imported provider. Without this the
            // onboarding activation funnel undercounts every imported login
            // (the happy path of the guided first-run flow). Rehearsals are not
            // real activations, so they stay out of the funnel.
            for (provider, method) in &outcome.imported_auth_labels {
                if !rehearsal {
                    crate::telemetry::record_auth_success(provider, method);
                }
            }
            // Preserve which runtime should become the first-run default. The old
            // synthetic `auto-import` provider discarded this information, so the
            // auth-refresh path kept the stale pre-import provider and validation
            // immediately failed. Prefer the exact OAuth/API-key route reported by
            // AuthStatus, then fall back to the deterministic imported-label order.
            let imported_provider = crate::auth::lifecycle::preferred_frontier_auth_provider(
                &crate::auth::AuthStatus::check_fast(),
            )
            .or_else(|| outcome.preferred_activation_provider())
            .unwrap_or("auto-import")
            .to_string();
            crate::bus::Bus::global().publish(crate::bus::BusEvent::LoginCompleted(
                crate::bus::LoginCompleted {
                    provider: imported_provider,
                    success: outcome.imported > 0,
                    message: outcome.render_markdown(),
                },
            ));
        });
    }
}
