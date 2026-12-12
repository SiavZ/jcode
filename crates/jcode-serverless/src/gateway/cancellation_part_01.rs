// Purpose: Preserve the cancellation implementation in bounded source parts.

pub(super) async fn handle_cancel(
    stream: &mut TcpStream,
    ctx: &TenantContext,
    method: &str,
    session_id: &str,
    turn_id: &str,
    metrics: &Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    if method != "POST" {
        return respond(
            stream,
            "405 Method Not Allowed",
            "text/plain",
            b"method not allowed",
        )
        .await;
    }
    if !valid_session_id(session_id) || !valid_session_id(turn_id) {
        return respond(
            stream,
            "400 Bad Request",
            "text/plain",
            b"invalid session or turn id",
        )
        .await;
    }
    let registry = Arc::clone(
        &metrics
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancellations,
    );
    match registry.cancel(ctx.tenant_id.as_key(), session_id, turn_id) {
        Ok(()) => {
            respond(
                stream,
                "202 Accepted",
                "application/json",
                br#"{"cancelled":true}"#,
            )
            .await
        }
        Err(_) => {
            respond(
                stream,
                "429 Too Many Requests",
                "text/plain",
                b"too many cancellation requests",
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_is_scoped_by_tenant_session_and_turn() {
        let registry = Arc::new(TurnCancellations::default());
        let mut first = registry.register("a", "s", "one").unwrap();
        let other = registry.register("b", "s", "one").unwrap();
        let mut working = registry.working_sessions();
        working.sort();
        assert_eq!(
            working,
            [("a".into(), "s".into()), ("b".into(), "s".into())]
        );
        registry.cancel("a", "s", "one").unwrap();
        first.signal.wait_for(|cancelled| *cancelled).await.unwrap();
        assert!(!*other.signal.borrow());
        drop(first);
        assert_eq!(registry.working_sessions(), [("b".into(), "s".into())]);
        let next = registry.register("a", "s", "two").unwrap();
        registry.cancel("a", "s", "one").unwrap();
        assert!(
            !*next.signal.borrow(),
            "late Stop must not cancel the next turn"
        );
    }

    #[tokio::test]
    async fn interleaves_reach_only_the_running_turn_and_stay_private() {
        let registry = Arc::new(TurnCancellations::default());
        let request = |text: &str| InterleaveRequest {
            content: text.into(),
            images: Vec::new(),
            client_id: Some("c1".into()),
        };
        assert!(!registry.interleave("a", "s", "t", request("early")));
        let active = registry.register("a", "s", "t").unwrap();
        assert!(registry.interleave("a", "s", "t", request("hi")));
        assert!(!registry.interleave("b", "s", "t", request("other tenant")));
        let json = serde_json::to_string(&registry.progress("a", "s", "t").unwrap()).unwrap();
        assert!(
            !json.contains("hi"),
            "inbox must not leak into progress: {json}"
        );
        let taken = with_live_progress(Arc::clone(&active.progress), async {
            let take = live_interleave_taker().unwrap();
            (take(), take())
        })
        .await;
        assert_eq!(taken.0, vec![request("hi")]);
        assert!(taken.1.is_empty());
        drop(active);
        assert!(!registry.interleave("a", "s", "t", request("late")));
    }

    #[tokio::test]
    async fn live_progress_is_reported_per_turn_and_cleared_on_finish() {
        let registry = Arc::new(TurnCancellations::default());
        let active = registry.register("a", "s", "t").unwrap();
        report_live_usage(Some(1), Some(1)); // outside a turn: no-op
        assert_eq!(registry.progress("a", "s", "t").unwrap().seq, 0);
        with_live_progress(Arc::clone(&active.progress), async {
            report_live_usage(Some(1200), Some(40));
            report_live_usage(Some(1200), Some(40));
        })
        .await;
        let snapshot = registry.progress("a", "s", "t").unwrap();
        assert_eq!(
            (snapshot.input_tokens, snapshot.output_tokens, snapshot.seq),
            (Some(1200), Some(40), 1)
        );
        assert_eq!(registry.admin_progress("a", "s"), Some(snapshot));
        assert!(registry.admin_progress("b", "s").is_none());
        assert!(registry.admin_progress("a", "other").is_none());
        assert!(registry.progress("b", "s", "t").is_none());
        drop(active);
        assert!(registry.progress("a", "s", "t").is_none());
    }

    #[tokio::test]
    async fn superseding_register_cancels_stale_turn_and_takes_over() {
        let registry = Arc::new(TurnCancellations::default());
        let mut stale = registry.register("a", "s", "old").unwrap();
        assert!(registry.register("a", "s", "new").is_err());
        let unwind = tokio::spawn(async move {
            stale.signal.wait_for(|cancelled| *cancelled).await.unwrap();
            drop(stale);
        });
        let next = registry
            .register_superseding("a", "s", "new")
            .await
            .unwrap();
        unwind.await.unwrap();
        assert!(!*next.signal.borrow());
    }

    #[test]
    fn pending_cancel_budget_is_tenant_scoped_and_never_blocks_active_stop() {
        let registry = Arc::new(TurnCancellations::default());
        let active = registry.register("full", "active", "live").unwrap();
        for index in 0..256 {
            registry
                .cancel("full", "pending", &index.to_string())
                .unwrap();
        }
        assert!(registry.cancel("full", "pending", "overflow").is_err());
        registry.cancel("other", "pending", "new").unwrap();
        registry.cancel("full", "active", "live").unwrap();
        assert!(*active.signal.borrow());
    }

    #[test]
    fn precancel_is_retained_and_disconnect_is_not_cancellation() {
        let registry = Arc::new(TurnCancellations::default());
        registry.cancel("a", "s", "before-post").unwrap();
        let precancelled = registry.register("a", "s", "before-post").unwrap();
        assert!(*precancelled.signal.borrow());
        drop(precancelled);
        let disconnected = registry.register("a", "s", "disconnect").unwrap();
        assert!(!*disconnected.signal.borrow());
        assert!(registry.register("a", "s", "concurrent").is_err());
        drop(disconnected);
        let next = registry.register("a", "s", "concurrent").unwrap();
        assert!(!*next.signal.borrow());
    }
}
