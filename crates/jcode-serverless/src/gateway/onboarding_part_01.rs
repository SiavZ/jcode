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
    fn live_sessions_are_classified_at_first_submission() {
        let dir = tempfile::tempdir().unwrap();
        let t = dir.path();
        record_event(t, "grant", None, "anthropic uploaded=0");
        record_submission(t, "s1", "anthropic", "hi");
        write(
            t,
            "sessions/s1.checkpoint.json",
            r#"{"prompt":"hi","in_flight":true}"#,
        );
        record_outcome(t, "s1", "409 Conflict", "not in vault", 1200, None);
        record_submission(t, "s2", "anthropic", "again");
        write(t, "sessions/s2.checkpoint.json", "{}");
        write(t, "sessions/s2.json", "{}");
        record_outcome(t, "s2", "200 OK", "", 3000, Some(1));
        record_submission(t, "s3", "openai", "later work");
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
        let t = dir.path();
        record_submission(t, "s1", "anthropic", "hi");
        // Another generation completed two sessions without this ledger.
        write(t, "sessions/s0.json", "{}");
        write(t, "sessions/s1.json", "{}");
        record_outcome(t, "s1", "200 OK", "", 10, Some(1));
        let snap = snapshot_tenant("t", t);
        assert_eq!(snap.first_completed_turn_unix_s, None);
        assert!(snap.events.iter().all(|e| e.kind != "completed"));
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
