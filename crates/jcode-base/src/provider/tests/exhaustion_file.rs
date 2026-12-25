// Purpose: Check the saved usage-limit marks: damaged files, removed accounts, clock changes, permissions and log text.
// Invariants: A damaged or stalled file costs no mark of this process and no log line names an account.
use super::*;
use crate::provider::account_failover::{
    account_exhausted, record_account_exhausted, reset_account_exhaustion_for_tests,
};

const KIND: AccountProviderKind = AccountProviderKind::Claude;

fn marks_file() -> std::path::PathBuf {
    crate::storage::jcode_dir()
        .unwrap()
        .join("account_exhaustion.json")
}

/// Labels of the saved marks. Tests without a home of their own may add others.
fn saved_labels() -> Vec<String> {
    let saved: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(marks_file()).unwrap()).unwrap();
    let labels = saved.iter().map(|mark| mark["label"].as_str().unwrap());
    labels.map(str::to_string).collect()
}

fn is_saved(label: &str) -> bool {
    saved_labels().iter().any(|saved| saved == label)
}

/// A new daemon on the same home: only the file is left of the marks.
fn restart() {
    reset_account_exhaustion_for_tests();
    let startup = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    startup.block_on(async { drop(MultiProvider::new_with_auth_status(<_>::default())) });
}

fn in_an_hour() -> Option<i64> {
    Some(chrono::Utc::now().timestamp() + 3600)
}

fn save_marks(marks: serde_json::Value) {
    std::fs::write(marks_file(), marks.to_string()).unwrap();
}

#[test]
fn a_damaged_file_does_not_stop_later_marks_from_being_saved() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        for (primary, backup) in [("[{\"kin", None), ("", Some("[{\"kin"))] {
            std::fs::write(marks_file(), primary).unwrap();
            if let Some(backup) = backup {
                std::fs::write(marks_file().with_extension("bak"), backup).unwrap();
            }
            record_account_exhausted(KIND, "claude-otter", in_an_hour());
            restart();
            assert!(account_exhausted(KIND, "claude-otter").is_some());
            crate::provider::account_failover::clear_account_exhausted(KIND, "claude-otter");
            restart();
            assert!(account_exhausted(KIND, "claude-otter").is_none());
        }
    });
}

/// Without a sync a power cut can leave the renamed file empty.
#[test]
fn a_mark_is_synced_and_only_its_owner_can_read_it() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        // As an older version left them.
        for file in [marks_file(), marks_file().with_extension("bak")] {
            std::fs::write(&file, "[]").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
        }
        let owner_only = |when: &str| {
            #[cfg(unix)]
            for file in [marks_file(), marks_file().with_extension("bak")] {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&file).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{when}: {}", file.display());
            }
        };
        restart();
        owner_only("after a start");
        for label in ["claude-otter", "claude-fox"] {
            let before = crate::storage::SYNCED_WRITES.get();
            record_account_exhausted(KIND, label, in_an_hour());
            assert!(crate::storage::SYNCED_WRITES.get() > before, "{label}");
            owner_only(label);
        }
    });
}

#[test]
fn marks_of_removed_accounts_leave_the_file() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        for label in ["claude-otter", "claude-fox"] {
            record_account_exhausted(KIND, label, in_an_hour());
        }
        crate::auth::claude::remove_account("claude-otter").unwrap();
        restart();
        assert!(!is_saved("claude-otter"), "dropped at the next start");
        assert!(is_saved("claude-fox"));
        assert!(account_exhausted(KIND, "claude-fox").is_some());

        crate::auth::claude::remove_account("claude-fox").unwrap();
        record_account_exhausted(KIND, "claude-panda", in_an_hour());
        assert!(!is_saved("claude-fox"), "dropped with the next mark");
        assert!(is_saved("claude-panda"));
    });
}

/// An account store that cannot be read says nothing about removed accounts.
#[test]
fn an_unreadable_account_store_costs_no_mark() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        record_account_exhausted(KIND, "claude-otter", in_an_hour());
        let store = crate::storage::jcode_dir().unwrap().join("auth.json");
        let accounts = std::fs::read(&store).unwrap();
        let backup = std::fs::read(store.with_extension("bak")).ok();
        std::fs::write(&store, "{").unwrap();
        std::fs::write(store.with_extension("bak"), "{").unwrap();
        restart();
        assert!(is_saved("claude-otter"));
        std::fs::write(&store, accounts).unwrap();
        if let Some(backup) = backup {
            std::fs::write(store.with_extension("bak"), backup).unwrap();
        }
        restart();
        assert!(account_exhausted(KIND, "claude-otter").is_some());
    });
}

/// The clock was set back after the mark was made: its 30 minutes would last
/// until the old time comes round again.
#[test]
fn a_mark_from_the_future_without_a_reset_time_has_expired() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        record_account_exhausted(KIND, "claude-otter", None);
        let now = chrono::Utc::now().timestamp();
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(marks_file()).unwrap()).unwrap();
        for mark in saved.as_array_mut().unwrap() {
            mark["recorded_at"] = (now + 86_400).into();
        }
        save_marks(saved.clone());
        restart();
        assert_eq!(account_exhausted(KIND, "claude-otter"), None);
        assert!(!is_saved("claude-otter"));

        // A reset time the provider gave does not depend on that clock.
        for mark in saved.as_array_mut().unwrap() {
            mark["resets_at"] = (now + 3600).into();
        }
        save_marks(saved);
        restart();
        assert_eq!(account_exhausted(KIND, "claude-otter"), Some(now + 3600));
    });
}

/// A stalled disk holds up the save, not the sessions that ask which account
/// is spent.
#[cfg(unix)]
#[test]
fn a_stalled_file_does_not_block_the_request_path() {
    with_account_failover_env(|| {
        store_claude_accounts(2);
        let made = jcode_env::command("mkfifo")
            .arg(marks_file())
            .status()
            .unwrap();
        assert!(made.success());
        let save = std::thread::spawn(|| {
            record_account_exhausted(KIND, "claude-otter", in_an_hour());
        });
        let (seen, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Known at once, while the save still waits for the file.
            while account_exhausted(KIND, "claude-otter").is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let _ = seen.send(());
        });
        // Reached only when the request path does wait for the file.
        let answered = answer.recv_timeout(std::time::Duration::from_secs(120));
        let stalled = !save.is_finished();
        std::fs::write(marks_file(), "[]").unwrap();
        save.join().unwrap();
        assert!(answered.is_ok(), "the request path waited for the file");
        assert!(stalled, "the file did not stall the save");
        assert!(is_saved("claude-otter"));
    });
}

/// Another daemon reads the file, adds its mark and writes the file back.
#[test]
fn marks_of_two_processes_at_the_same_moment_are_both_kept() {
    with_account_failover_env(|| {
        store_claude_accounts(3);
        record_account_exhausted(KIND, "claude-fox", in_an_hour());
        let other = std::fs::File::create(marks_file().with_extension("lock")).unwrap();
        other.lock().unwrap();
        let mut read: Vec<serde_json::Value> =
            serde_json::from_slice(&std::fs::read(marks_file()).unwrap()).unwrap();
        let ours = std::thread::spawn(|| {
            record_account_exhausted(KIND, "claude-otter", in_an_hour());
        });
        while account_exhausted(KIND, "claude-otter").is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut theirs = read[0].clone();
        theirs["label"] = "claude-panda".into();
        theirs["login"] = serde_json::Value::Null;
        read.push(theirs);
        save_marks(read.into());
        drop(other);
        ours.join().unwrap();
        for label in ["claude-otter", "claude-fox", "claude-panda"] {
            assert!(is_saved(label), "{label}: {:?}", saved_labels());
        }
    });
}

const LOG_CHILD: &str = "JCODE_TEST_EXHAUSTION_LOG_CHILD";

/// Runs in a process of its own, because the log file is opened once.
#[test]
fn log_child() {
    if jcode_env::var_os(LOG_CHILD).is_none() {
        return;
    }
    store_claude_accounts(2);
    crate::logging::init();
    // A read error can quote what it found in the file.
    save_marks(serde_json::json!(["claude-otter", "user0@example.com"]));
    restart();
    record_account_exhausted(KIND, "claude-otter", in_an_hour());
    // Now neither reading nor writing works.
    std::fs::remove_file(marks_file()).unwrap();
    std::fs::create_dir(marks_file()).unwrap();
    record_account_exhausted(KIND, "claude-otter", in_an_hour());
}

#[test]
fn no_log_line_about_the_marks_names_an_account() {
    use sha2::Digest;
    let home = tempfile::tempdir().unwrap();
    let test = std::thread::current()
        .name()
        .unwrap()
        .replace("no_log_line_about_the_marks_names_an_account", "log_child");
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .args(["--exact", &test])
        .env("JCODE_HOME", home.path())
        .env(LOG_CHILD, "1")
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{printed}");
    assert!(printed.contains("1 passed"), "{printed}");
    let mut log = String::new();
    for file in std::fs::read_dir(home.path().join("logs")).unwrap() {
        let file = file.unwrap().path();
        if file.is_file() {
            log.push_str(&std::fs::read_to_string(file).unwrap());
        }
    }
    let about: Vec<_> = log
        .lines()
        .filter(|line| line.contains("usage-limit mark") || line.contains("account_exhaustion"))
        .collect();
    assert!(
        about.iter().any(|line| line.contains("Could not save")),
        "{log}"
    );
    let hash = hex::encode(sha2::Sha256::digest("user0@example.com"));
    for secret in ["otter", "user0", "example.com", &hash] {
        assert!(
            !about.iter().any(|line| line.contains(secret)),
            "{about:#?}"
        );
    }
}
