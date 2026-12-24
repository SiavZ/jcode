// Purpose: The account a client is told during a usage-limit failover.
// Invariants: The backup account is never reported as the session's choice.
use super::*;

/// A fresh attach while a failover serves the session reports the assigned account.
#[test]
fn auth_never_again_a_fresh_attach_reports_the_assigned_account_not_the_backup() {
    let mut state = SessionUiState::from_history_fields(
        Some("Claude Code".into()),
        Some(MODEL.into()),
        vec![MODEL.into()],
        serde_json::from_value(json!(cli_routes())).unwrap(),
        None,
    );
    let account = json!({"provider":"claude-code","label":BACKUP,"pinned":true,
        "home":{"provider":"claude-code","label":"synthetic-default","pinned":true,"is_default":true}});
    state.adopt_accounts(&[serde_json::from_value(account).unwrap()]);
    assert_eq!(
        state.current_model_id().unwrap(),
        id_of(cli_route(None, MODEL))
    );
}
