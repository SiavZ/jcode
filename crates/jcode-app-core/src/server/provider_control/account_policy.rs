use super::*;

pub(in crate::server) async fn handle_window_account_failover(
    id: u64,
    args: &[String],
    agent: &Arc<Mutex<Agent>>,
    tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let action = match args {
        [] => Ok(None),
        [value] => match value.as_str() {
            "status" => Ok(None),
            "on" => Ok(Some(Some(true))),
            "off" => Ok(Some(Some(false))),
            "default" => Ok(Some(None)),
            _ => Err(anyhow::anyhow!(
                "Usage: /account failover on|off|default|status"
            )),
        },
        _ => Err(anyhow::anyhow!(
            "Usage: /account failover on|off|default|status"
        )),
    };
    let apply = move |agent: &mut Agent, tx: &mpsc::UnboundedSender<ServerEvent>| {
        if tx.is_closed() {
            return;
        }
        let result = action.and_then(|setting| {
            let changed = setting.is_some();
            if let Some(setting) = setting { agent.set_account_failover(setting)?; }
            let provider = agent.provider_handle();
            Ok(ServerEvent::RuntimeCommandResult {
                id,
                command: "ssh_account".into(),
                data: serde_json::json!({"operation":"failover", "policy_changed": changed, "account_window":
                    crate::provider::account_routes::account_window_snapshot(provider.as_ref(), agent.session_for_split())}),
                message: crate::provider::account_failover::policy_status(agent.session_for_split()),
            })
        });
        let response = result.unwrap_or_else(|error| ServerEvent::Error {
            id,
            message: format!("Could not update window account failover: {error:#}"),
            retry_after_secs: None,
        });
        if let Err(error) = tx.send(response) {
            crate::logging::debug(&format!(
                "Account policy acknowledgement receiver closed: {error}"
            ));
        }
    };
    if let Ok(mut agent) = agent.try_lock() {
        apply(&mut agent, tx);
    } else {
        spawn_deferred_agent_mutation("account_failover", id, Arc::clone(agent), tx.clone(), apply)
            .await;
    }
}

#[cfg(test)]
#[path = "account_policy_tests.rs"]
mod tests;
