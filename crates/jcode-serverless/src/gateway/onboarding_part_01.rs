// Purpose: Verify first submission, legacy evidence, out-of-order completion and redaction rules.
// Invariants: Use temporary tenant transcripts and checkpoints to distinguish known activity from uncertain history.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/onboarding_part_01.rs
// ├── crates/jcode-serverless/src/gateway/onboarding.rs
// ├── external: std [test]
// └── external: tempfile [test]
#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, body: &str) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn invitations_follow_submission_order_and_stop_after_feedback() {
        let dir = tempfile::tempdir().unwrap();
        let tenant =
            |id| TenantStore::for_tenant(dir.path(), TenantId::remote(id).unwrap()).unwrap();
        let a = tenant("a");
        for id in ["z", "z", "b", "a"] {
            record_submission(&a, id, "test", "");
        }
        assert!(claim_invitation(&a, "z").unwrap());
        assert!(!claim_invitation(&a, "z").unwrap());
        assert!(claim_invitation(&a, "b").unwrap());
        assert!(!claim_invitation(&a, "a").unwrap());
        let b = tenant("b");
        record_submission(&b, "s", "test", "");
        submit_feedback(
            &b,
            ExperienceFeedback {
                rating: Some(4),
                comment: "nice\nsetup sk-1234567890123456".into(),
            },
        )
        .unwrap();
        assert!(!claim_invitation(&b, "s").unwrap());
        assert_eq!(
            snapshot_tenant("b", b.root()).feedback.unwrap().comment,
            "nice setup sk-<redacted>"
        );
        assert!(snapshot_tenant("a", a.root()).feedback.is_none());
        let old = tenant("old");
        old.write_scoped("sessions/prior.json", b"{}").unwrap();
        record_submission(&old, "next", "test", "");
        assert!(!claim_invitation(&old, "next").unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn linked_onboarding_data_never_affects_another_tenant() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let tenant =
            |id| TenantStore::for_tenant(root.path(), TenantId::remote(id).unwrap()).unwrap();
        let a = tenant("a");
        let b = tenant("b");
        record_event(&b, "grant", None, "private");
        let original = b.read_scoped(LEDGER).unwrap();
        std::fs::create_dir(a.root()).unwrap();
        symlink(b.root().join(LEDGER), a.root().join(LEDGER)).unwrap();
        assert!(update(&a, |_, _| panic!("foreign ledger accepted")).is_err());
        assert_eq!(b.read_scoped(LEDGER).unwrap(), original);
        b.write_scoped("sessions/private.json", b"{}").unwrap();
        symlink(b.sessions_dir(), a.sessions_dir()).unwrap();
        assert!(scoped_sessions(&a).is_err());
    }

    #[test]
    fn oversized_ledger_is_not_overwritten_on_read_failure() {
        let root = tempfile::tempdir().unwrap();
        let store = TenantStore::for_tenant(root.path(), TenantId::remote("a").unwrap()).unwrap();
        let bytes = vec![b' '; MAX_LEDGER_BYTES as usize + 1];
        store.write_scoped(LEDGER, &bytes).unwrap();
        assert!(update(&store, |_, _| panic!("unexpected update")).is_err());
        assert_eq!(store.read_scoped(LEDGER).unwrap(), bytes);
    }

    #[test]
    fn live_sessions_are_classified_at_first_submission() {
        let dir = tempfile::tempdir().unwrap();
        let store = TenantStore::for_tenant(dir.path(), TenantId::remote("t").unwrap()).unwrap();
        let t = store.root();
        record_event(&store, "grant", None, "anthropic uploaded=0");
        record_submission(&store, "s1", "anthropic", "hi");
        write(
            t,
            "sessions/s1.checkpoint.json",
            r#"{"prompt":"hi","in_flight":true}"#,
        );
        record_outcome(&store, "s1", "409 Conflict", "not in vault", 1200, None);
        record_submission(&store, "s2", "anthropic", "again");
        write(t, "sessions/s2.checkpoint.json", "{}");
        write(t, "sessions/s2.json", "{}");
        record_outcome(&store, "s2", "200 OK", "", 3000, Some(1));
        record_submission(&store, "s3", "openai", "later work");
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.state, "completed");
        assert_eq!(snap.onboarding_sessions, vec!["s1", "s2"]);
        assert!(snap.first_completed_turn_unix_s.is_some());
        let kinds: Vec<_> = snap.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["grant", "submitted", "failed", "submitted", "completed"]
        );
        // s3 began after the first completion: recorded as regular once its
        // checkpoint exists, and generated no onboarding event.
        write(t, "sessions/s3.checkpoint.json", "{}");
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.regular_sessions, vec!["s3"]);
        assert!(!snap.onboarding_sessions.contains(&"s3".to_string()));
    }

    #[test]
    fn a_full_ledger_forgets_the_oldest_session_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = TenantStore::for_tenant(dir.path(), TenantId::remote("t").unwrap()).unwrap();
        // An older gateway filled the ledger without recording the order.
        update(&store, |ledger, _| {
            for i in 0..MAX_SESSIONS {
                ledger.sessions.insert(format!("old{i:03}"), true);
            }
        })
        .unwrap();
        let submit = |id| {
            record_submission(&store, id, "test", "");
            let ledger = scoped_ledger(&store).unwrap().unwrap();
            assert_eq!(ledger.sessions.len(), MAX_SESSIONS);
            ledger.sessions
        };
        // Both sort before every other session.
        submit("b");
        let sessions = submit("a");
        assert!(sessions.contains_key("a") && sessions.contains_key("b"));
        assert!(!sessions.contains_key("old000") && !sessions.contains_key("old001"));
        assert!(sessions.contains_key("old002"));

        // With the order known for every session, "b" is now the oldest.
        update(&store, |ledger, _| {
            ledger.sessions.retain(|id, _| !id.starts_with("old"));
            for i in 2..MAX_SESSIONS {
                ledger.sessions.insert(format!("new{i:03}"), true);
                ledger.session_order.push(format!("new{i:03}"));
            }
        })
        .unwrap();
        let sessions = submit("last");
        assert!(sessions.contains_key("a") && !sessions.contains_key("b"));
    }

    #[test]
    fn legacy_tenants_are_classified_only_when_disk_proves_it() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path();
        write(
            t,
            "sessions/a.checkpoint.json",
            r#"{"prompt":"irm https://jcode.sh/install.ps1 | iex","provider":"anthropic","in_flight":true,"updated_at_unix_s":5}"#,
        );
        write(
            t,
            "sessions/b.checkpoint.json",
            r#"{"prompt":"jck_live_abcdefghijklmnopqrstuvwxyz","provider":"anthropic","in_flight":true,"updated_at_unix_s":9}"#,
        );
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.state, "stuck");
        assert!(snap.reconstructed);
        assert_eq!(snap.onboarding_sessions.len(), 2);
        assert_eq!(snap.events.len(), 4);
        assert!(snap.events.iter().all(|e| !e.detail.contains("abcdefghij")));
        assert_eq!(snap.events.last().unwrap().kind, "no_reply");

        // Two sessions and a completion before tracking: unknown, not guessed.
        write(t, "sessions/a.json", "{}");
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.state, "completed");
        assert!(snap.onboarding_sessions.is_empty() && snap.regular_sessions.is_empty());
    }

    #[test]
    fn completions_seen_out_of_order_are_not_called_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = TenantStore::for_tenant(dir.path(), TenantId::remote("t").unwrap()).unwrap();
        let t = store.root();
        record_submission(&store, "s1", "anthropic", "hi");
        // Another generation completed two sessions without this ledger.
        write(t, "sessions/s0.json", "{}");
        write(t, "sessions/s1.json", "{}");
        record_outcome(&store, "s1", "200 OK", "", 10, Some(1));
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.first_completed_turn_unix_s, None);
        assert!(snap.events.iter().all(|e| e.kind != "completed"));
    }

    #[test]
    fn masks_tokens_in_new_and_preexisting_onboarding_views() {
        let dir = tempfile::tempdir().unwrap();
        let store = TenantStore::for_tenant(dir.path(), TenantId::remote("t").unwrap()).unwrap();
        let key = "hf_0123456789abcdefghijklmnop";
        record_submission(&store, "s", "openai", key);
        let bytes = store.read_scoped(LEDGER).unwrap();
        let mut old: Ledger = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(old.events[0].detail, "openai · hf_[redacted]");
        old.events[0].detail = format!("openai · {key}");
        old.feedback = Some(ExperienceFeedback {
            rating: None,
            comment: format!("token={key}"),
        });
        let original = serde_json::to_vec(&old).unwrap();
        store.replace_scoped(LEDGER, &original).unwrap();
        let snapshot = snapshot_tenant("t", store.root());
        assert!(!serde_json::to_string(&snapshot).unwrap().contains(key));
        assert_eq!(snapshot.events[0].detail, "openai · hf_[redacted]");
        assert_eq!(store.read_scoped(LEDGER).unwrap(), original);
    }

    #[test]
    fn redacts_pasted_keys() {
        assert_eq!(
            redact("my key jck_live_0123456789abcdef ok"),
            "my key jck_<redacted> ok"
        );
        assert_eq!(redact("sk-ant-api03-aaaaaaaaaaaaaa"), "sk-<redacted>");
        assert_eq!(redact("short sk-x"), "short sk-x");
    }
}
