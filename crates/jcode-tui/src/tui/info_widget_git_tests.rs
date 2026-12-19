// Purpose: Check single and dual repository rows, path markers, diff statistics and edit destination parsing.
// Invariants: Keep repository state labels and marker legends consistent with displayed rows. Exercise real repository collection alongside parser fixtures.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_edited_paths.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── external: ratatui [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: unicode-width [test]
use super::super::edited_paths::{edited_paths_from_tool_call, resolve_edited_path};
use super::*;

#[test]
fn changes_footer_aggregates_directories_without_repeating_file_counts() {
    let data = InfoWidgetData {
        git_info: Some(info(
            &[('M', "src/a.rs"), ('M', "src/b.rs"), ('?', "tests/c.rs")],
            3,
        )),
        ..Default::default()
    };
    let card = render_changes_framed(&data, Rect::new(0, 0, 40, 5));
    assert_eq!(card.footer.unwrap().to_string(), "2 dirs");
    let mut dual_data = data;
    dual_data.dual_git_info = Some(super::super::super::cloud_git::DualGitInfo {
        local_is_source: true,
        local: super::super::super::cloud_git::RepoState::Loading,
        cloud: super::super::super::cloud_git::RepoState::Loading,
    });
    assert_eq!(
        render_changes_framed(&dual_data, Rect::new(0, 0, 40, 5))
            .footer
            .unwrap()
            .to_string(),
        "local → cloud"
    );
}

fn info(files: &[(char, &str)], total: usize) -> GitInfo {
    GitInfo {
        branch: "main".to_string(),
        modified: files.len(),
        staged: 0,
        untracked: 0,
        ahead: 1,
        behind: 0,
        dirty_files: files.iter().map(|(s, p)| DirtyFile::new(*s, *p)).collect(),
        dirty_total: total,
        ..Default::default()
    }
}

fn text(lines: &[Line<'static>]) -> String {
    lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn changes_lists_files_without_repeating_branch_or_counts() {
    let data = InfoWidgetData {
        git_info: Some(info(
            &[
                ('M', "crates/x/src/agent/turn_execution.rs"),
                ('?', "notes.md"),
            ],
            2,
        )),
        ..Default::default()
    };
    let out = text(&render_git_widget(&data, Rect::new(0, 0, 30, 5)));
    assert!(out.contains("M  turn_execution.rs"), "{out}");
    assert!(out.contains("?  notes.md"), "{out}");
    assert!(
        !out.contains("main"),
        "branch belongs to the status line: {out}"
    );
    assert!(
        !out.contains("↑1"),
        "counts belong to the status line: {out}"
    );
}

#[test]
fn changes_overflow_counts_files_beyond_the_capture_cap() {
    let files: Vec<(char, &str)> = (0..10).map(|_| ('M', "a.rs")).collect();
    let git = info(&files, 23);
    let data = InfoWidgetData {
        git_info: Some(git.clone()),
        ..Default::default()
    };
    let lines = render_git_widget(&data, Rect::new(0, 0, 30, 10));
    assert_eq!(lines.len() as u16, changes_height(&git));
    assert!(text(&lines).contains("+19 more"), "{}", text(&lines));
}

#[test]
fn clean_or_ahead_only_tree_has_no_changes_widget() {
    assert!(!changes_has_data(&info(&[], 0)));
    assert_eq!(changes_height(&info(&[], 0)), 0);
}

#[test]
fn display_path_keeps_parent_for_generic_names_and_rename_targets() {
    assert_eq!(
        changes_display_path("crates/a/src/tool/mod.rs"),
        "tool/mod.rs"
    );
    assert_eq!(changes_display_path("src/foo.rs"), "foo.rs");
    assert_eq!(changes_display_path("old.rs -> new/place.rs"), "place.rs");
    assert_eq!(changes_display_path("scratch/"), "scratch/");
}

#[test]
fn dual_git_states_are_labeled_width_safe_and_mark_only_cloud_edits() {
    use crate::tui::cloud_git::{DualGitInfo, RepoState};
    let repo = GitInfo {
        branch: "main界".into(),
        dirty_total: 1,
        dirty_files: vec![DirtyFile::new('M', "shared\n界name.rs")],
        repo_root: Some("/same".into()),
        modified: 1,
        ..Default::default()
    };
    let data = InfoWidgetData {
        dual_git_info: Some(DualGitInfo {
            local_is_source: true,
            local: RepoState::Ready(repo.clone()),
            cloud: RepoState::Ready(repo),
        }),
        agent_edited: std::sync::Arc::new(
            [std::path::PathBuf::from("/same/shared\n界name.rs")]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    };
    assert!(data.has_data_for(super::super::WidgetKind::GitStatus));
    let rows: Vec<String> = render_git_widget(&data, Rect::new(0, 0, 50, 10))
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(rows[0].starts_with("Cloud VM: main界"));
    assert!(rows[1].contains('●'));
    assert!(rows[2].starts_with("Local: main界"));
    assert!(!rows[3].contains('●'));
    for width in 0..=50 {
        let lines = render_git_widget(&data, Rect::new(0, 0, width, 10));
        for line in lines {
            let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
            assert!(
                unicode_width::UnicodeWidthStr::width(text.as_str()) <= width as usize,
                "{width}: {text:?}"
            );
            assert!(!text.chars().any(char::is_control));
        }
    }
}

#[test]
fn dual_git_keeps_clean_missing_and_unavailable_repositories_visible() {
    use crate::tui::cloud_git::{DualGitInfo, RepoState};
    for cloud in [
        RepoState::Loading,
        RepoState::Unavailable,
        RepoState::NoRepository,
        RepoState::Ready(GitInfo {
            branch: "clean-branch".into(),
            ..Default::default()
        }),
    ] {
        let data = InfoWidgetData {
            dual_git_info: Some(DualGitInfo {
                local_is_source: true,
                cloud,
                local: RepoState::Unavailable,
            }),
            ..Default::default()
        };
        assert_eq!(super::super::changes_section_height(&data), 2);
        let rows = render_git_widget(&data, Rect::new(0, 0, 70, 2));
        assert_eq!(rows.len(), 2);
        let text: String = rows
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
            .collect();
        assert!(text.contains("Cloud VM:"));
        assert!(text.contains("Local: unavailable"));
    }
}

#[test]
fn porcelain_pairs_collapse_to_one_letter() {
    use crate::tui::app::helpers::porcelain_status_letter as l;
    assert_eq!(l(b'?', b'?'), '?');
    assert_eq!(l(b' ', b'M'), 'M');
    assert_eq!(l(b'M', b' '), 'M');
    assert_eq!(l(b'A', b' '), 'A');
    assert_eq!(l(b'A', b'M'), 'M');
    assert_eq!(l(b' ', b'D'), 'D');
    assert_eq!(l(b'R', b' '), 'R');
    assert_eq!(l(b'U', b'U'), 'U');
    assert_eq!(l(b'A', b'A'), 'U');
}

#[test]
fn line_counts_align_right_and_agent_edits_get_a_dot() {
    let root = std::path::PathBuf::from("/repo");
    let git = GitInfo {
        dirty_files: vec![
            DirtyFile::new('M', "src/agent/turn_execution.rs").with_lines(84, 12),
            DirtyFile::new('M', "src/model_names.rs").with_lines(264, 8),
            DirtyFile::new('?', "notes.md").with_lines(5, 0),
        ],
        dirty_total: 3,
        repo_root: Some(root.clone()),
        ..Default::default()
    };
    let data = InfoWidgetData {
        git_info: Some(git),
        agent_edited: std::sync::Arc::new(
            [root.join("src/agent/turn_execution.rs")]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    };
    let lines = render_git_widget(&data, Rect::new(0, 0, 32, 5));
    let rows: Vec<String> = lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert!(rows[0].starts_with("M● turn_execution.rs"), "{rows:#?}");
    assert!(rows[1].starts_with("M  model_names.rs"), "{rows:#?}");
    assert!(rows[0].ends_with("+84 −12"), "{rows:#?}");
    assert!(rows[1].ends_with("+264 −8"), "{rows:#?}");
    for r in &rows {
        assert_eq!(
            unicode_width::UnicodeWidthStr::width(r.as_str()),
            32,
            "{r:?}"
        );
    }
}

#[test]
fn overflow_row_reports_totals_across_all_files() {
    let files: Vec<DirtyFile> = (0..10)
        .map(|i| DirtyFile::new('M', format!("f{i}.rs")).with_lines(1, 1))
        .collect();
    let data = InfoWidgetData {
        git_info: Some(GitInfo {
            dirty_files: files,
            dirty_total: 23,
            added_total: 410,
            removed_total: 96,
            ..Default::default()
        }),
        ..Default::default()
    };
    let lines = render_git_widget(&data, Rect::new(0, 0, 32, 10));
    let last: String = lines
        .last()
        .unwrap()
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(
        last.contains("+19 more") && last.ends_with("+410 −96 all"),
        "{last:?}"
    );
}

#[test]
fn narrow_width_drops_counts_before_the_name() {
    let data = InfoWidgetData {
        git_info: Some(GitInfo {
            dirty_files: vec![DirtyFile::new('M', "turn_execution.rs").with_lines(84, 12)],
            dirty_total: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let row: String = render_git_widget(&data, Rect::new(0, 0, 16, 3))[0]
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(!row.contains("+84"), "{row:?}");
    assert!(row.contains("turn_exec"), "{row:?}");
}

#[test]
fn edited_paths_cover_edit_write_and_both_patch_formats() {
    use serde_json::json;
    assert_eq!(
        edited_paths_from_tool_call("edit", &json!({"file_path": "/r/a.rs"})),
        ["/r/a.rs"]
    );
    assert_eq!(
        edited_paths_from_tool_call("write", &json!({"file_path": "b.rs"})),
        ["b.rs"]
    );
    let codex = "*** Begin Patch\n*** Update File: x/c.rs\n@@\n-a\n+b\n*** Add File: d.rs\n+x\n*** End Patch";
    assert_eq!(
        edited_paths_from_tool_call("apply_patch", &json!({"patch_text": codex})),
        ["x/c.rs", "d.rs"]
    );
    let unified = "--- a/e.rs\n+++ b/e.rs\n@@\n-a\n+b\n";
    assert_eq!(
        edited_paths_from_tool_call("apply_patch", &json!({"patch_text": unified})),
        ["e.rs"]
    );
    assert!(edited_paths_from_tool_call("read", &json!({"file_path": "a.rs"})).is_empty());
    assert!(edited_paths_from_tool_call("bash", &json!({"command": "rm a"})).is_empty());
}

#[test]
fn edited_paths_resolve_against_working_dir_and_match_repo_paths() {
    let p = resolve_edited_path("../src/./a.rs", Some("/home/me/jcode/crates"));
    assert_eq!(p, std::path::PathBuf::from("/home/me/jcode/src/a.rs"));
    let set: std::collections::HashSet<_> = [p].into_iter().collect();
    let root = std::path::Path::new("/home/me/jcode");
    assert!(is_agent_edited(Some(root), "src/a.rs", &set));
    assert!(!is_agent_edited(Some(root), "src/b.rs", &set));
    assert!(!is_agent_edited(None, "src/a.rs", &set));
}

#[test]
fn numstat_parses_plain_binary_and_renamed_paths() {
    let m = crate::tui::app::helpers::parse_numstat(
        "84\t12\tsrc/a.rs\n-\t-\tlogo.png\n3\t1\tsrc/{old => new}/b.rs\n2\t2\told.rs => new.rs\n",
    );
    assert_eq!(m["src/a.rs"], (Some(84), Some(12)));
    assert_eq!(m["logo.png"], (None, None));
    assert_eq!(m["src/new/b.rs"], (Some(3), Some(1)));
    assert_eq!(m["new.rs"], (Some(2), Some(2)));
}

/// Real-repo probe: runs the production git gather against the working
/// directory and renders the Changes widget. Run on demand with
/// `cargo test -p jcode-tui -- --ignored real_repo_changes --nocapture`.
#[test]
#[ignore]
fn real_repo_changes_widget() {
    let info = crate::tui::app::helpers::gather_git_info_inner().expect("inside a git repo");
    let data = InfoWidgetData {
        git_info: Some(info.clone()),
        ..Default::default()
    };
    println!(
        "dirty_total={} +{} -{}",
        info.dirty_total, info.added_total, info.removed_total
    );
    for l in render_git_widget(&data, Rect::new(0, 0, 36, 5)) {
        println!(
            "|{}|",
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        );
    }
    assert!(info.repo_root.is_some());
    let ordered: Vec<_> = info.dirty_files.iter().map(|f| f.modified_at).collect();
    assert!(ordered.windows(2).all(|w| w[0] >= w[1]), "newest first");
}
