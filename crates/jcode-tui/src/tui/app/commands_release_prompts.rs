// Purpose: Compose commit, merge and platform release instructions for agent turns.
// Invariants: Keep staging and publication separate and require checks on the pushed revision.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_release_prompts.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/commands_release_prompts.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands/release.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/release_commands.rs
// └── crates/jcode-tui/src/tui/app/tests/merge_command.rs
pub(super) fn build_release_prompt(
    fast_preparation: Option<&str>,
    release_instruction: &str,
) -> String {
    let mut prompt = if fast_preparation.is_some() {
        build_commit_push_prompt()
    } else {
        let mut prompt = String::from(
            "Check for a matching unfinished release first. If resuming, reuse its verified metadata SHA and version in a clean worktree, skip the bump and push, and resume the driver below. For a new release on main/master, make logical source commits but push them together with the metadata in one normal push to avoid duplicate CI runs. ",
        );
        prompt.push_str(&build_commit_prompt());
        prompt
    };
    prompt.push(' ');
    prompt.push_str("Then cut a release. Find the last published release tag (gh release list --exclude-drafts --exclude-pre-releases, or git describe --tags --abbrev=0 if no draft tags exist) and review everything that changed since it to pick the semver bump: patch for fixes and small internal changes, minor for new features, major only for breaking changes. ");
    if let Some(preparation) = fast_preparation {
        prompt.push_str(preparation);
        prompt.push(' ');
    }
    prompt.push_str("Bump the version in the root Cargo.toml, refresh Cargo.lock with `cargo metadata --format-version 1 > /dev/null` and review its diff, and, if the repo has a changelog/ directory, write a user-facing changelog entry changelog/v<version>.json following changelog/README.md (translate all commits since the last published release into user-visible effects, skip internal-only changes, update changelog/index.json, group visual changes under **Visual & UI** in `visual_ui`). ");
    prompt.push_str("For each visible CLI change, including highlights, add a matching Kitty example scene to `changelog/visuals/v<version>/<bullet-slug>.json` with the release metadata. Follow `scripts/release_visuals/README.md`. Use synthetic inputs, assert both states and crop out unrelated widgets, timers and private data. ");
    prompt.push_str("For every `visual_ui` bullet, create a separate before/after PNG showing that specific change (four bullets require four distinct PNGs). Use the scene with `--bin-dir` and `--discord-dir changelog/discord` if both versioned executables are available. Otherwise use matching real `client:cells:64x34` frames and `jcode-compose` as described in changelog/README.md. Inspect each PNG with `read`. Regenerate any image whose highlights do not isolate the exact bullet. ");
    prompt.push_str("When `visual_ui` is nonempty, create or update `changelog/discord/v<version>.json` covering the full changelog with current `changelog_sha256`. Copy each visual bullet verbatim and list its PNG in the same message's `attachments` array in bullet order. Without visual changes, update any existing Discord override or remove it for automatic full notes. ");
    if fast_preparation.is_some() {
        prompt.push_str(
            "Run `python3 -m unittest scripts/test_post_discord_release.py` before committing. ",
        );
    } else {
        prompt.push_str("Run `python3 scripts/remote_release.py preflight` before committing metadata. Fix actionable failures in scope and rerun the checks without weakening gates or including unrelated edits. ");
    }
    prompt.push_str("Commit the version bump together with the changelog entry as one release-metadata commit, and push. Stop on push failure. ");
    prompt.push_str("Record the exact SHA of the pushed release-metadata commit on main/master. Before invoking a tagging or staging release helper (including scripts/quick-release.sh), wait for repository CI on that exact SHA to complete successfully and verify every mandatory check and job is green. Recheck that HEAD still matches that SHA and the worktree is clean. Never tag on missing, pending, skipped, cancelled, or failed checks. Wait through indexing and pending checks, do not treat them as failures. Stop on unsuccessful checks or an expired wait and diagnose the exact run. Never bypass CI prerequisites with flags, environment variables, manual tag pushes, or direct release publication. ");
    prompt.push_str(release_instruction);
    prompt.push_str(" Keep fast artifacts stage-only on a draft. Wait for the release workflow to finish full publication, then verify every required platform asset, signatures, checksums, published release downloads, and installer smoke checks before reporting success. Distinguish staging or a triggered workflow from completed publication. Do not force-push or move existing tags. ");
    prompt.push_str("Only after verified publication, if this release has scenes, run `python3 scripts/release_visuals/render.py --output <scratch> changelog/visuals/v<version>/*.json` against the published binaries. Inspect both frames and the diff, then follow the website checklist in `scripts/release_visuals/README.md` to publish only reviewed comparisons and verify their live links on desktop and mobile. Report gallery status separately from the CLI release. Finally, report the new version, the commits created, the exact-SHA CI result, the tag push, and the verified release status.");
    prompt
}

pub(in crate::tui::app) fn build_fast_release_prompt() -> String {
    build_release_prompt(
        Some(
            "Only after pushing the current source commit and verifying successful exact-SHA CI, and before editing Cargo.toml or the changelog for the version bump, run scripts/quick-release.sh --prepare-fast v<version>. It must refresh the warm target/selfdev cache for the Linux x86_64 binary while the existing Cargo version is unchanged and record the prepared commit.",
        ),
        "Then run scripts/quick-release.sh --fast-local v<version> only after the pushed release-metadata exact-SHA CI gate is green. It must wrap the prepared selfdev binary with the release identity and stage that Linux asset on a draft release only, never publish immediately. Let the release workflow replace it with the portable Linux artifact while adding macOS, Windows, FreeBSD, signatures, and final checksums before publication. Do not run the separate local macOS cross-build. If preparation is stale or the release-metadata commit contains code changes, stop instead of staging a binary that differs from the tag.",
    )
}

pub(in crate::tui::app) fn build_fast_macos_release_prompt() -> String {
    build_release_prompt(
        Some(
            "Only after pushing the current source commit and verifying successful exact-SHA CI, and before editing Cargo.toml or the changelog for the version bump, run scripts/quick-release.sh --prepare-fast-macos v<version>. It must cross-build and record the macOS arm64 binary with the future release identity while the release metadata is still unchanged.",
        ),
        "Then run scripts/quick-release.sh --fast-macos-local v<version> only after the pushed release-metadata exact-SHA CI gate is green. It must validate and stage the prepared macOS arm64 asset on a draft release only, never publish immediately. Let the release workflow replace it with the signoff artifact and add macOS Intel, Linux, Windows, FreeBSD, signatures, and final checksums before publication. If preparation is stale or the release-metadata commit contains code changes, stop instead of staging a binary that differs from the tag.",
    )
}

pub(in crate::tui::app) fn build_remote_release_prompt() -> String {
    let jcode_release = build_release_prompt(
        None,
        "Start `python3 scripts/remote_release.py publish v<version> --sha <full-metadata-sha>` immediately after the push in a long-running background task. This driver owns the CI wait above and calls scripts/quick-release.sh --remote only after green CI, without any local build. It follows the matching tag workflow and verifies publication. Monitor the task through completion, not just tag creation. If interrupted, resume with the same tag and SHA, never a fresh bump or a moved tag. On a fixable CI failure before tagging, repair the cause, preflight and push a follow-up commit, then use its exact SHA for the same version. After a tag exists, diagnose or rerun its original workflow, never retag. Report the actual signing mode, including any unsigned Windows override. Leave publication gated on remote checks.",
    );
    format!(
        "First identify the repository in the current working directory from its git remote, release documentation, package manifests, existing tags, and CI workflows. Only use the following Jcode-specific procedure when this is the Jcode self-development repository and both scripts/remote_release.py and scripts/quick-release.sh exist: {jcode_release} Otherwise, use the repository's own established release conventions. Inspect its release documentation, workflows, scripts, manifests, tag format, and recent releases before changing anything. Make logical commits for current work without disturbing unrelated changes and push them normally. Determine the next version from this repository's versioning scheme and user-visible changes, update only the version files and changelog formats it actually uses, validate the metadata, commit and push it, verify successful exact-SHA CI with every mandatory job green for that pushed release-metadata commit, waiting through pending checks, then trigger the repository's documented remote release mechanism. Wait for full publication and verify published downloads and installer smoke checks before claiming success. Prefer a tag-triggered or workflow-dispatch CI release that performs builds and publication remotely. Do not assume the project uses Cargo, changelog JSON, v-prefixed tags, or scripts/quick-release.sh. Do not build release artifacts locally unless this repository explicitly requires it and no remote release path exists. Never force-push, move an existing tag, bypass remote release gates, or invent a release process. Report the detected release convention, version, commits, tag or workflow invocation, and remote release status."
    )
}

pub(in crate::tui::app) fn build_merge_prompt() -> String {
    String::from(
        "Merge the current Git branch into the repository's main or master branch, then leave HEAD attached to that destination branch in the session's working directory. \
        This is an explicit request to integrate this branch and switch to the destination, not merely to reset HEAD. \
        First inspect the repository, current branch, git status (including staged, unstaged, and untracked files), worktrees, and any merge/rebase/cherry-pick/revert in progress. \
        If there are uncommitted changes, an operation in progress, or a detached/unborn HEAD, stop and explain without changing anything. Do not auto-commit, stash, clean, or discard work. \
        Select an existing local main or master branch. If both exist, use the configured remote default only when it unambiguously names one of them; otherwise ask which to use. If neither exists, stop rather than inventing a destination. \
        If already on the destination branch, report that and do nothing. If the destination is checked out in another worktree, stop rather than forcing a checkout or modifying that worktree. \
        Record the source branch and both commit IDs, inspect the commits and diff being integrated, and honor the repository's validation requirements before merging. Stop if validation fails. \
        Recheck that the worktree is clean and both branch tips are unchanged before switching. Use git switch to the destination and a normal non-interactive git merge --no-edit of the recorded source commit, allowing a fast-forward when possible. \
        Never reset, rebase, squash, force-update refs, bypass hooks, push, delete branches, or include unrelated branches. \
        If this merge conflicts, do not resolve conflicts automatically: abort only the merge you just started and return to the original branch when safe. If recovery fails, stop and report the exact state without destructive cleanup. \
        After a successful merge, rerun the appropriate validation against the combined result. If it fails, report the failure and leave the completed merge intact rather than resetting it or claiming success. \
        Verify the final branch, clean status, and that the source commit is an ancestor of HEAD before claiming success. Report the source, destination, resulting commit, validation, and that nothing was pushed.",
    )
}

pub(in crate::tui::app) fn build_merge_remote_release_prompt() -> String {
    format!(
        "Merge the current branch and then cut a remote release from the destination branch. Execute these two phases in order. \
        Phase 1 (merge only, no push or release): {} \
        Gate: proceed to Phase 2 only after Phase 1 successfully merges the source and all post-merge validation passes, \
        HEAD is attached to the selected destination, the worktree is clean, and the recorded source commit is an ancestor of HEAD. \
        If Phase 1 stops for any reason (including already being on the destination branch), has conflicts, fails validation, \
        or needs clarification, stop the entire workflow without pushing, tagging, or releasing. \
        The no-push rule and nothing-pushed report above apply to Phase 1 only. \
        Phase 2 (remote release): stay on the verified destination branch and release its merged HEAD, never the original feature branch. \
        Do not auto-commit any unexpected work that appears between phases. Stop if the destination branch or HEAD changes unexpectedly. \
        Stop on any push failure before creating a tag or triggering a release. {} \
        Finally report the merge source and destination, validation results, release version, push result, and remote release status. \
        Distinguish a triggered remote workflow from a completed publication.",
        build_merge_prompt(),
        build_remote_release_prompt(),
    )
}

pub(in crate::tui::app) fn build_commit_prompt() -> String {
    "Make interactive, logical commits for the current uncommitted work. Inspect the git state first, including unstaged and staged changes. Group related changes into small coherent commits, staging only the files or hunks that belong together. Preserve unrelated user or agent work, do not discard changes, and do not amend existing commits unless clearly necessary. For each commit, use a concise conventional-style message when possible. Validate as appropriate for the changed files before committing, and report the commits created plus any remaining uncommitted changes.".to_string()
}

pub(in crate::tui::app) fn build_commit_push_prompt() -> String {
    let mut prompt = build_commit_prompt();
    prompt.push(' ');
    prompt.push_str(
        "After creating the commits, push them to the remote tracking branch with git push (set the upstream with git push -u if the branch has no upstream yet). If the push fails, report the error instead of force-pushing, and never force-push or rewrite already-pushed history. Finally, report the commits created and the push result.",
    );
    prompt
}
