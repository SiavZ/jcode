// Purpose: Build the arguments that resume a cloud session from the picker.
// Invariants: Only a session that is away on another host gives a handoff.
// Outbound module/file tree:
// src/cli/tui_launch/cloud_resume.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── external: std [test]
// └── external: tempfile [test]
use crate::tui;

pub(super) fn resume_target_cloud_handoff(
    target: &jcode_tui_session_picker::ResumeTarget,
) -> Option<tui::CloudHandoff> {
    let jcode_tui_session_picker::ResumeTarget::JcodeSession { session_id } = target else {
        return None;
    };
    let lease = crate::storage::read_session_lease(session_id)?;
    Some(tui::CloudHandoff::RemoteResume {
        session_id: session_id.clone(),
        host: lease.away_host?,
        working_dir: lease.repo_root,
    })
}

pub(super) fn cloud_resume_target_args(
    target: &jcode_tui_session_picker::ResumeTarget,
) -> Option<Vec<String>> {
    let tui::CloudHandoff::RemoteResume {
        session_id,
        host,
        working_dir,
    } = resume_target_cloud_handoff(target)?
    else {
        return None;
    };
    let mut args = vec!["--ssh".into(), host];
    if let Ok(binary) = jcode_env::var("JCODE_CLOUD_REMOTE_BINARY") {
        args.extend(["--ssh-binary".into(), binary]);
    }
    if let Some(dir) = working_dir {
        args.extend(["--remote-working-dir".into(), dir]);
    }
    args.extend(["--resume".into(), session_id]);
    Some(args)
}

#[cfg(test)]
mod cloud_resume_tests {
    use super::*;

    #[test]
    fn standalone_cloud_resume_uses_passive_handoff_and_ssh_args() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        struct RestoreHome(Option<std::ffi::OsString>);
        impl Drop for RestoreHome {
            fn drop(&mut self) {
                if let Some(value) = &self.0 {
                    crate::env::set_var("JCODE_HOME", value);
                } else {
                    crate::env::remove_var("JCODE_HOME");
                }
            }
        }
        let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
        crate::env::set_var("JCODE_HOME", home.path());
        let target = jcode_tui_session_picker::ResumeTarget::JcodeSession {
            session_id: "cloud-picker-test".into(),
        };
        assert!(resume_target_cloud_handoff(&target).is_none());
        assert!(cloud_resume_target_args(&target).is_none());
        let mut lease = crate::storage::SessionLease {
            session_id: "cloud-picker-test".into(),
            epoch: 1,
            away_host: Some("cloud-box".into()),
            repo_root: Some("/workspace/project with spaces".into()),
            last_sync_snapshot: None,
            last_sync_head: None,
            updated_at: "2026-10-27T00:00:00Z".into(),
        };
        crate::storage::write_session_lease(&lease).unwrap();
        assert_eq!(
            resume_target_cloud_handoff(&target),
            Some(tui::CloudHandoff::RemoteResume {
                session_id: lease.session_id.clone(),
                host: "cloud-box".into(),
                working_dir: lease.repo_root.clone(),
            })
        );
        let args = cloud_resume_target_args(&target).unwrap();
        assert!(args.windows(2).any(|pair| pair == ["--ssh", "cloud-box"]));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--resume", "cloud-picker-test"])
        );
        assert!(
            args.windows(2)
                .any(|pair| { pair == ["--remote-working-dir", "/workspace/project with spaces"] })
        );
        assert!(!args.iter().any(|arg| arg == "--socket"));
        lease.away_host = None;
        crate::storage::write_session_lease(&lease).unwrap();
        assert!(resume_target_cloud_handoff(&target).is_none());
        assert!(cloud_resume_target_args(&target).is_none());
    }
}
