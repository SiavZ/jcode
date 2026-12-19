// Purpose: Compare frequency and recency ranking, root resolution, most recent repository selection and launch key assignments.
// Invariants: Use fixed UTC dates for scoring and temporary directories for real repository and session file discovery.
// Outbound module/file tree:
// crates/jcode-import-core/src/repo_ranking/tests.rs
// ├── crates/jcode-import-core/src/repo_ranking.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use chrono::TimeZone;

fn ts(y: i32, m: u32, d: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap()
}

/// Resolver that pretends every path under one of `roots` belongs to that
/// root, mimicking git-root folding without touching disk.
fn fake_resolver(roots: &'static [&'static str]) -> impl FnMut(&Path) -> Option<PathBuf> {
    move |p: &Path| {
        let s = p.to_string_lossy().to_string();
        roots
            .iter()
            .filter(|r| s == **r || s.starts_with(&format!("{r}/")))
            .max_by_key(|r| r.len())
            .map(|r| PathBuf::from(*r))
    }
}

#[test]
fn folds_subdirectories_into_repo_root() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("/u/jeremy/proj", Some(ts(2026, 6, 24))),
        SessionLocation::new("/u/jeremy/proj/crates/a", Some(ts(2026, 6, 24))),
        SessionLocation::new("/u/jeremy/proj/crates/b", Some(ts(2026, 6, 23))),
    ];
    let ranked = rank_repositories_with(
        &locs,
        now,
        &RankOptions::default(),
        fake_resolver(&["/u/jeremy/proj"]),
    );
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].path, "/u/jeremy/proj");
    assert_eq!(ranked[0].session_count, 3);
}

#[test]
fn recency_outranks_raw_frequency() {
    let now = ts(2026, 6, 25);
    // `old` has many sessions but all a year old; `fresh` has fewer but
    // recent. With a 21-day half-life, fresh should win.
    let mut locs = vec![];
    for _ in 0..20 {
        locs.push(SessionLocation::new("/repo/old", Some(ts(2025, 6, 25))));
    }
    for _ in 0..4 {
        locs.push(SessionLocation::new("/repo/fresh", Some(ts(2026, 6, 24))));
    }
    let ranked = rank_repositories_with(
        &locs,
        now,
        &RankOptions::default(),
        fake_resolver(&["/repo/old", "/repo/fresh"]),
    );
    assert_eq!(ranked[0].path, "/repo/fresh");
    assert_eq!(ranked[1].path, "/repo/old");
}

#[test]
fn excluded_paths_are_dropped() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("/home/jeremy", Some(ts(2026, 6, 24))),
        SessionLocation::new("/home/jeremy/work", Some(ts(2026, 6, 24))),
    ];
    let opts = RankOptions {
        excluded_paths: vec![PathBuf::from("/home/jeremy")],
        ..RankOptions::default()
    };
    let ranked = rank_repositories_with(
        &locs,
        now,
        &opts,
        fake_resolver(&["/home/jeremy", "/home/jeremy/work"]),
    );
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].path, "/home/jeremy/work");
}

#[test]
fn non_git_dirs_dropped_when_required() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("/repo/a", Some(ts(2026, 6, 24))),
        SessionLocation::new("/not/a/repo", Some(ts(2026, 6, 24))),
    ];
    let ranked = rank_repositories_with(
        &locs,
        now,
        &RankOptions::default(),
        fake_resolver(&["/repo/a"]),
    );
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].path, "/repo/a");
}

#[test]
fn non_git_dirs_kept_when_not_required() {
    let now = ts(2026, 6, 25);
    let locs = vec![SessionLocation::new("/not/a/repo", Some(ts(2026, 6, 24)))];
    let opts = RankOptions {
        require_git_root: false,
        ..RankOptions::default()
    };
    let ranked = rank_repositories_with(&locs, now, &opts, |_| None);
    assert_eq!(ranked.len(), 1);
    assert_eq!(ranked[0].path, "/not/a/repo");
}

#[test]
fn private_prefix_folds_with_plain_path() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("/private/tmp/x", Some(ts(2026, 6, 24))),
        SessionLocation::new("/tmp/x", Some(ts(2026, 6, 24))),
    ];
    let opts = RankOptions {
        require_git_root: false,
        ..RankOptions::default()
    };
    let ranked = rank_repositories_with(&locs, now, &opts, |_| None);
    assert_eq!(ranked.len(), 1, "private/ and plain path should fold");
    assert_eq!(ranked[0].path, "/tmp/x");
    assert_eq!(ranked[0].session_count, 2);
}

#[test]
fn timestampless_sessions_still_count_with_floor_weight() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("/repo/a", None),
        SessionLocation::new("/repo/a", None),
    ];
    let opts = RankOptions {
        require_git_root: false,
        ..RankOptions::default()
    };
    let ranked = rank_repositories_with(&locs, now, &opts, |_| None);
    assert_eq!(ranked[0].session_count, 2);
    assert!(ranked[0].score > 0.0);
}

#[test]
fn empty_working_dirs_are_ignored() {
    let now = ts(2026, 6, 25);
    let locs = vec![
        SessionLocation::new("", Some(ts(2026, 6, 24))),
        SessionLocation::new("   ", Some(ts(2026, 6, 24))),
    ];
    let ranked = rank_repositories_with(&locs, now, &RankOptions::default(), |_| {
        Some(PathBuf::from("/x"))
    });
    assert!(ranked.is_empty());
}

#[test]
fn most_recent_repository_prefers_newest_activity_over_frequency() {
    let locations = vec![
        SessionLocation::new("/work/old/a", Some(ts(2025, 1, 1))),
        SessionLocation::new("/work/old/b", Some(ts(2025, 1, 2))),
        SessionLocation::new("/work/old/c", Some(ts(2025, 1, 3))),
        SessionLocation::new("/work/recent/src", Some(ts(2025, 2, 1))),
    ];

    let selected = most_recent_repository_with(
        &locations,
        &[],
        fake_resolver(&["/work/old", "/work/recent"]),
    );

    assert_eq!(selected, Some(PathBuf::from("/work/recent")));
}

#[test]
fn most_recent_repository_excludes_home_and_breaks_ties_by_path() {
    let locations = vec![
        SessionLocation::new("/home/me", Some(ts(2025, 2, 1))),
        SessionLocation::new("/work/zeta/src", Some(ts(2025, 2, 1))),
        SessionLocation::new("/work/alpha/src", Some(ts(2025, 2, 1))),
    ];

    let mut resolve = fake_resolver(&["/work/zeta", "/work/alpha"]);
    let selected = most_recent_repository_with(&locations, &[PathBuf::from("/home/me")], |path| {
        if path == Path::new("/home/me") {
            Some(path.to_path_buf())
        } else {
            resolve(path)
        }
    });

    assert_eq!(selected, Some(PathBuf::from("/work/alpha")));
}

#[test]
fn most_recent_repository_resolves_real_git_fixture_roots() {
    let temp = tempfile::tempdir().expect("temp dir");
    let home = temp.path().join("home");
    let old_repo = home.join("old-project");
    let recent_repo = home.join("recent-project");
    std::fs::create_dir_all(old_repo.join(".git")).expect("old git fixture");
    std::fs::create_dir_all(recent_repo.join(".git")).expect("recent git fixture");
    std::fs::create_dir_all(recent_repo.join("src")).expect("recent source fixture");
    let locations = vec![
        SessionLocation::new(old_repo.to_string_lossy(), Some(ts(2025, 1, 1))),
        SessionLocation::new(
            recent_repo.join("src").to_string_lossy(),
            Some(ts(2025, 2, 1)),
        ),
    ];

    let selected = most_recent_repository(&locations, &[home]);

    assert_eq!(
        selected.map(|path| path.canonicalize().expect("selected repository")),
        Some(recent_repo.canonicalize().expect("recent repository"))
    );
}

fn repo(path: &str, score: f64) -> RankedRepo {
    RankedRepo {
        path: path.to_string(),
        session_count: 1,
        score,
        last_used: None,
    }
}

#[test]
fn plan_assigns_top_repo_home_then_next_repos() {
    let ranked = vec![
        repo("/u/jeremy/jcode", 600.0),
        repo("/u/jeremy/scrollwm", 100.0),
        repo("/u/jeremy/sideproj", 50.0),
        repo("/u/jeremy/fourth", 10.0),
        repo("/u/jeremy/fifth", 5.0),
    ];
    let plan = build_launch_hotkey_plan(
        Path::new("/u/jeremy"),
        &ranked,
        &DEFAULT_LAUNCH_HOTKEY_CHORDS,
    );
    // Slots: top, home, #2, #3, #4 -> 5 chords total.
    assert_eq!(plan.len(), 5);
    assert_eq!(plan[0].chord, "cmd+;");
    assert_eq!(plan[0].dir, "/u/jeremy/jcode");
    assert_eq!(plan[1].chord, "cmd+'");
    assert_eq!(plan[1].dir, "/u/jeremy");
    assert_eq!(plan[1].label, "home");
    assert_eq!(plan[2].chord, "cmd+[");
    assert_eq!(plan[2].dir, "/u/jeremy/scrollwm");
    assert_eq!(plan[3].chord, "cmd+]");
    assert_eq!(plan[3].dir, "/u/jeremy/sideproj");
    assert_eq!(plan[4].chord, "cmd+\\");
    assert_eq!(plan[4].dir, "/u/jeremy/fourth");
}

#[test]
fn plan_skips_home_if_it_appears_in_ranking() {
    let ranked = vec![
        repo("/u/jeremy", 999.0), // home ranked #1, should not take a repo slot
        repo("/u/jeremy/jcode", 600.0),
    ];
    let plan = build_launch_hotkey_plan(
        Path::new("/u/jeremy"),
        &ranked,
        &DEFAULT_LAUNCH_HOTKEY_CHORDS,
    );
    // Top repo slot is jcode (home filtered out), then home gets cmd+'.
    assert_eq!(plan[0].dir, "/u/jeremy/jcode");
    assert_eq!(plan[1].dir, "/u/jeremy");
    // No duplicate dir bound to two chords.
    let mut dirs: Vec<&str> = plan.iter().map(|p| p.dir.as_str()).collect();
    dirs.sort();
    dirs.dedup();
    assert_eq!(dirs.len(), plan.len());
}

#[test]
fn plan_truncates_to_available_repos() {
    let ranked = vec![repo("/u/jeremy/only", 600.0)];
    let plan = build_launch_hotkey_plan(
        Path::new("/u/jeremy"),
        &ranked,
        &DEFAULT_LAUNCH_HOTKEY_CHORDS,
    );
    // top repo + home only.
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].dir, "/u/jeremy/only");
    assert_eq!(plan[1].dir, "/u/jeremy");
}

#[test]
fn plan_with_no_repos_still_binds_home() {
    let plan = build_launch_hotkey_plan(Path::new("/u/jeremy"), &[], &DEFAULT_LAUNCH_HOTKEY_CHORDS);
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].chord, "cmd+;");
    assert_eq!(plan[0].dir, "/u/jeremy");
    assert_eq!(plan[0].label, "home");
}

#[test]
fn collect_reads_working_dirs_and_skips_junk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let write = |name: &str, body: &str| {
        std::fs::write(dir.path().join(name), body).unwrap();
    };
    write(
        "session_a.json",
        r#"{"working_dir":"/Users/jeremy/jcode-github","id":"a"}"#,
    );
    write(
        "session_b.json",
        r#"{"working_dir":"/Users/jeremy/scrollwm","id":"b"}"#,
    );
    // No working_dir -> skipped.
    write("session_c.json", r#"{"id":"c"}"#);
    // .bak sibling -> skipped (not .json suffix match).
    write("session_a.bak", r#"{"working_dir":"/should/not/count"}"#);
    // Not JSON -> skipped.
    write("notes.json", "this is not json");

    let mut locs = collect_jcode_session_locations(dir.path());
    locs.sort_by(|a, b| a.working_dir.cmp(&b.working_dir));
    let dirs: Vec<&str> = locs.iter().map(|l| l.working_dir.as_str()).collect();
    assert_eq!(
        dirs,
        vec!["/Users/jeremy/jcode-github", "/Users/jeremy/scrollwm"]
    );
    // mtime-derived timestamp is populated.
    assert!(locs.iter().all(|l| l.last_used.is_some()));
}

#[test]
fn collect_missing_dir_is_empty() {
    let locs = collect_jcode_session_locations(Path::new("/nonexistent/jcode/sessions"));
    assert!(locs.is_empty());
}
