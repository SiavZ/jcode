//! Purpose: Verify a refused route change never revives the route of a model the daemon has left.
//! Invariants: Accounts are synthetic. Protocol fixtures use private streams and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/route_fallback_tests.rs
//! └── src/cli/acp/route_pin_tests.rs
use super::*;

#[tokio::test]
async fn auth_never_again_a_refusal_after_a_model_fallback_does_not_revive_the_old_route() {
    let catalog: ServerEvent = serde_json::from_value(json!({"type":"available_models_updated",
        "provider_name":"Claude Code","provider_model":OTHER_MODEL,
        "available_models":[MODEL, OTHER_MODEL],"available_model_routes":cli_routes()}))
    .unwrap();
    // The daemon moves to another model while the change waits, and says so either way.
    for fallback in [changed(0, OTHER_MODEL, "Claude Code"), catalog] {
        let (session, _daemon) = on_home();
        let backup = id_of(cli_route(Some(BACKUP), MODEL));
        set_session_model(&session, 7, &backup, true).await.unwrap();
        let mut state = session.ui_state.lock().await;
        assert!(state.apply_model_event(&fallback));
        let refused: ServerEvent = serde_json::from_value(json!({"type":"model_changed","id":7,
            "model":OTHER_MODEL,"error":"account unavailable"}))
        .unwrap();
        assert!(state.apply_model_event(&refused));
        assert_eq!(
            state.current_model_id().unwrap(),
            id_of(cli_route(Some(HOME), OTHER_MODEL)),
            "the session runs on the fallback model"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn auth_never_again_a_restart_after_a_model_fallback_does_not_revive_the_old_route() {
    let (old, _daemon) = on_home();
    {
        let mut state = old.ui_state.lock().await;
        state.model = Some(OTHER_MODEL.into());
        state.select_route(Some(selection(cli_route(Some(HOME), OTHER_MODEL))));
    }
    let backup = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    set_session_model(&old, 7, &backup, true).await.unwrap();
    // The fallback lands on the model the next daemon restores.
    let fallback = changed(0, MODEL, "Claude Code");
    assert!(old.ui_state.lock().await.apply_model_event(&fallback));
    let (_runtime, _session, routed, mut output) =
        reattached(old, Some("account unavailable")).await;
    assert_eq!(routed.lock().unwrap().len(), 1);
    assert_eq!(
        told(&mut output).await,
        id_of(cli_route(Some(HOME), MODEL)),
        "the client must not be told a route of a model the daemon does not run"
    );
}
