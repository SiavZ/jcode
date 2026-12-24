# Purpose: Test preview publication with a fake GitHub CLI for moving and pinned master.
# Invariants: The fake CLI makes no network request.
# Outbound module/file tree:
# scripts/preview_publication_cases.py
# ├── external: json [test]
# ├── external: os [test]
# ├── external: pathlib [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: unittest [test]
# └── scripts/preview_release.py
"""Preview publication tests with a fake GitHub CLI, for moving and pinned master."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import preview_release as preview

SHA = "a" * 40
TAG = "v1.0.0-preview.12"


class PreviewPublicationTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        for name in preview.ASSETS:
            (self.directory / name).write_bytes(b"test binary archive")
        self.calls = []
        self.stale = False
        self.incomplete = False
        self.existing = False
        self.corrupt_asset = None
        self.changed_tag = False

    def fake_gh(self, *args):
        self.calls.append(args)
        if args[0] == "api":
            if "--slurp" in args:
                return json.dumps([[{"ref": f"refs/tags/{TAG}"}]] if self.existing else [[]])
            if "-X" not in args:
                return json.dumps({"object": {"sha": "b" * 40 if self.changed_tag else SHA}})
            return "{}"
        if args[:2] == ("release", "view"):
            paths = list(self.directory.iterdir())
            assets = [{"name": p.name, "size": p.stat().st_size, "state": "uploaded"} for p in paths]
            if self.incomplete:
                assets.pop()
            if self.corrupt_asset == "size":
                assets[0]["size"] += 1
            elif self.corrupt_asset == "state":
                assets[0]["state"] = "new"
            elif self.corrupt_asset == "duplicate":
                assets[-1] = assets[0]
            return json.dumps({"isDraft": True, "isPrerelease": True, "assets": assets})
        return ""

    def head(self, repository, sha):
        self.calls.append(("head", repository, sha))
        if self.stale and sum(call[0] == "head" for call in self.calls) == 2:
            raise ValueError("master advanced")

    def publish(self, ci_error=None, pinned=False):
        with (patch.object(preview, "gh", side_effect=self.fake_gh),
              patch.object(preview, "require_head", side_effect=self.head),
              patch.object(preview, "change_notes", return_value="## What changed\n\nTest change\n\n"),
              patch.object(preview, "authorize", side_effect=ci_error) as authorize):
            preview.publish(preview.REPOSITORY, SHA, TAG, self.directory, pinned=pinned)
        authorize.assert_called_once_with(preview.REPOSITORY, SHA, timeout=0, preview=True)

    def test_complete_assets_publish_only_as_nonlatest_prerelease(self):
        self.publish()
        create = next(call for call in self.calls if call[:2] == ("release", "create"))
        self.assertIn("--draft", create)
        self.assertIn("--prerelease", create)
        self.assertIn("--latest=false", create)
        self.assertIn("--verify-tag", create)
        notes = create[create.index("--notes") + 1]
        self.assertLess(notes.index("## What changed"), notes.index("## First-time preview setup"))
        for instruction in ("Existing stable versions do not support", "SHA256SUMS",
                            "extract the entire archive", "full path", "update --channel preview",
                            "update --channel stable", "v1.0.0"):
            self.assertIn(instruction, notes)
        self.assertEqual(self.calls[-2], ("head", preview.REPOSITORY, SHA))
        self.assertEqual(self.calls[-1][:3], ("release", "edit", TAG))
        self.assertIn("--latest=false", self.calls[-1])
        self.assertIn("--prerelease", self.calls[-1])
        self.assertIn("--draft=false", self.calls[-1])
        checksums = (self.directory / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(len(checksums), len(preview.ASSETS))
        self.assertTrue(all(len(line.split()[0]) == 64 for line in checksums))
        self.assertFalse(any("workflow" in call for call in self.calls))

    def test_missing_or_empty_asset_never_creates_tag(self):
        for mode in ("missing", "empty", "extra"):
            with self.subTest(mode=mode):
                asset = self.directory / preview.ASSETS[0]
                if mode == "missing":
                    asset.unlink()
                elif mode == "empty":
                    asset.write_bytes(b"")
                else:
                    asset.write_bytes(b"binary")
                    (self.directory / "unexpected.exe").write_bytes(b"binary")
                with self.assertRaises(ValueError):
                    self.publish()
                self.assertEqual(self.calls, [])

    def test_failed_ci_never_creates_tag(self):
        with self.assertRaisesRegex(RuntimeError, "failed CI"):
            self.publish(RuntimeError("failed CI"))
        self.assertEqual(self.calls, [])

    def test_stale_head_leaves_draft_unpublished(self):
        self.stale = True
        with self.assertRaisesRegex(ValueError, "master advanced"):
            self.publish()
        self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))

    def test_incomplete_remote_assets_leave_draft_unpublished(self):
        self.incomplete = True
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.publish()
        self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))

    def test_mutated_tag_leaves_draft_unpublished(self):
        self.changed_tag = True
        with self.assertRaisesRegex(ValueError, "tag changed"):
            self.publish()
        self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))

    def test_wrong_remote_size_state_or_duplicate_is_rejected(self):
        for corruption in ("size", "state", "duplicate"):
            with self.subTest(corruption=corruption):
                self.corrupt_asset = corruption
                with self.assertRaisesRegex(ValueError, "incomplete"):
                    self.publish()
                self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))
                (self.directory / "SHA256SUMS").unlink()

    def test_existing_tag_is_never_overwritten(self):
        self.existing = True
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.publish()
        self.assertFalse(any("POST" in call for call in self.calls))

    def test_only_canonical_repository_preview_tag_and_full_sha(self):
        for repo, sha, tag in (("fork/jcode", SHA, TAG), (preview.REPOSITORY, "abc", TAG),
                               (preview.REPOSITORY, SHA, "v1.0.0"),
                               (preview.REPOSITORY, SHA, "v1.0.0-preview.0"),
                               (preview.REPOSITORY, SHA, "v1.0.0-preview.1;evil")):
            with self.subTest(repo=repo, sha=sha, tag=tag), self.assertRaises(ValueError):
                preview.validate(repo, sha, tag)

    def test_stable_v1_tag_stops_preview_without_confusing_preview_tags(self):
        for refs, stopped in ((["refs/tags/v1.0.0"], True),
                              (["refs/tags/v1.0.0-preview.3"], False), ([], False)):
            response = [[{"ref": ref} for ref in refs]]
            with self.subTest(refs=refs), patch.object(preview, "gh", return_value=json.dumps(response)):
                if stopped:
                    with self.assertRaisesRegex(ValueError, "preview publishing has ended"):
                        preview.require_preview_window(preview.REPOSITORY)
                else:
                    preview.require_preview_window(preview.REPOSITORY)

    def test_v1_sunset_during_staging_leaves_draft_unpublished(self):
        with (patch.object(preview, "require_preview_window",
                           side_effect=[None, ValueError("preview publishing has ended")]),
              self.assertRaisesRegex(ValueError, "preview publishing has ended")):
            self.publish()
        self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))

    def test_stable_v1_tag_before_build_prevents_any_publication(self):
        with (patch.object(preview, "require_preview_window",
                           side_effect=ValueError("preview publishing has ended")),
              self.assertRaisesRegex(ValueError, "preview publishing has ended")):
            self.publish()
        self.assertEqual(self.calls, [])

    def test_head_mismatch_fails_closed(self):
        with patch.object(preview, "api", return_value={"object": {"sha": "b" * 40}}):
            with self.assertRaisesRegex(ValueError, "master advanced"):
                preview.require_head(preview.REPOSITORY, SHA)


class PinnedPreviewTests(PreviewPublicationTests):
    def setUp(self):
        super().setUp()
        self.heads = ["b" * 40, "c" * 40]
        self.bases = [SHA, SHA]
        environment = patch.dict(os.environ, {"GITHUB_EVENT_NAME": "workflow_dispatch",
                                              "GITHUB_REF": "refs/heads/master",
                                              "GITHUB_SHA": SHA})
        environment.start()
        self.addCleanup(environment.stop)

    def fake_gh(self, *args):
        if args == ("api", f"repos/{preview.REPOSITORY}/git/ref/heads/master"):
            self.calls.append(args)
            return json.dumps({"object": {"sha": self.heads.pop(0)}})
        if args[0] == "api" and "/compare/" in args[1]:
            self.calls.append(args)
            return json.dumps({"merge_base_commit": {"sha": self.bases.pop(0)}})
        return super().fake_gh(*args)

    def test_pinned_ancestral_snapshot_publishes_and_rechecks_latest_master(self):
        self.publish(pinned=True)
        comparisons = [call for call in self.calls if call[0] == "api" and "/compare/" in call[1]]
        self.assertEqual(comparisons, [
            ("api", f"repos/{preview.REPOSITORY}/compare/{SHA}...{'b' * 40}"),
            ("api", f"repos/{preview.REPOSITORY}/compare/{SHA}...{'c' * 40}")])
        self.assertEqual(self.calls[-2], comparisons[-1])
        self.assertEqual(self.calls[-1][:2], ("release", "edit"))
        self.assertFalse(any(call[0] == "head" for call in self.calls))

    def test_pinned_identical_master_needs_no_comparison(self):
        self.heads = [SHA, SHA]
        self.publish(pinned=True)
        self.assertFalse(any("/compare/" in call[1] for call in self.calls if call[0] == "api"))

    def test_pinned_invalid_event_ref_or_sha_never_writes(self):
        for key, value in (("GITHUB_EVENT_NAME", "push"),
                           ("GITHUB_EVENT_NAME", "pull_request"),
                           ("GITHUB_EVENT_NAME", ""),
                           ("GITHUB_REF", "refs/heads/feature"),
                           ("GITHUB_REF", "refs/tags/v1.0.0"),
                           ("GITHUB_SHA", "b" * 40)):
            with self.subTest(key=key, value=value), patch.dict(os.environ, {key: value}):
                with self.assertRaisesRegex(ValueError, "manual master dispatch"):
                    self.publish(pinned=True)
                self.assertFalse(any("POST" in call or call[0] == "release" for call in self.calls))

    def test_pinned_nonancestor_never_creates_tag(self):
        self.bases = ["d" * 40]
        with self.assertRaisesRegex(ValueError, "not an ancestor"):
            self.publish(pinned=True)
        self.assertFalse(any("POST" in call or call[0] == "release" for call in self.calls))

    def test_pinned_lost_ancestry_during_staging_never_publishes(self):
        self.bases = [SHA, "d" * 40]
        with self.assertRaisesRegex(ValueError, "not an ancestor"):
            self.publish(pinned=True)
        self.assertTrue(any(call[:2] == ("release", "create") for call in self.calls))
        self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))

    def test_pinned_malformed_comparison_fails_closed(self):
        for response in ({}, {"merge_base_commit": {}}, {"merge_base_commit": {"sha": ""}}):
            with self.subTest(response=response), patch.object(
                    preview, "api", side_effect=[{"object": {"sha": "b" * 40}}, response]):
                with self.assertRaisesRegex(ValueError, "not an ancestor"):
                    preview.require_snapshot(preview.REPOSITORY, SHA, pinned=True)

    def test_pinned_keeps_asset_tag_and_stable_window_gates(self):
        for mode in ("incomplete", "changed_tag", "existing", "stable"):
            with self.subTest(mode=mode):
                self.heads = ["b" * 40, "c" * 40]
                self.bases = [SHA, SHA]
                self.calls = []
                for attribute in ("incomplete", "changed_tag", "existing"):
                    setattr(self, attribute, attribute == mode)
                with patch.object(preview, "require_preview_window",
                                  side_effect=ValueError("stable window ended") if mode == "stable" else None):
                    with self.assertRaises(ValueError):
                        self.publish(pinned=True)
                self.assertFalse(any(call[:2] == ("release", "edit") for call in self.calls))
                checksum = self.directory / "SHA256SUMS"
                if checksum.exists():
                    checksum.unlink()

    def test_pinned_failed_exact_sha_ci_never_creates_tag(self):
        with self.assertRaisesRegex(RuntimeError, "failed CI"):
            self.publish(RuntimeError("failed CI"), pinned=True)
        self.assertEqual(self.calls, [])

    def test_cli_forwards_pinned_to_both_actions(self):
        for action in ("check-head", "publish"):
            with (self.subTest(action=action),
                  patch.object(sys, "argv", ["preview_release.py", action, "--repo", preview.REPOSITORY,
                                             "--sha", SHA, "--tag", TAG, "--pinned"]),
                  patch.object(preview, "require_preview_window"),
                  patch.object(preview, "require_snapshot") as snapshot,
                  patch.object(preview, "publish") as publish):
                preview.main()
                if action == "check-head":
                    snapshot.assert_called_once_with(preview.REPOSITORY, SHA, True)
                else:
                    publish.assert_called_once_with(preview.REPOSITORY, SHA, TAG, "dist", pinned=True)
