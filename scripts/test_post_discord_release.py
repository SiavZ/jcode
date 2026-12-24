#!/usr/bin/env python3
# Purpose: Test release announcements against a fake Discord webhook.
# Invariants: No network request is made and every test runs from this file.
# Outbound module/file tree:
# scripts/test_post_discord_release.py
# ├── external: git [test]
# ├── external: hashlib [test]
# ├── external: io [test]
# ├── external: json [test]
# ├── external: pathlib [test]
# ├── external: subprocess [test]
# ├── external: sys [test]
# ├── external: tempfile [test]
# ├── external: unittest [test]
# ├── external: zipfile [test]
# ├── scripts/discord_release_delivery_cases.py
# ├── scripts/discord_release_format_cases.py
# └── scripts/discord_release_test_support.py

from __future__ import annotations

import io
import tempfile
import json
from pathlib import Path
import subprocess
import unittest
import zipfile
from unittest import mock
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from discord_release_test_support import MODULE, WebhookHandler  # noqa: E402
from discord_release_delivery_cases import DiscordDeliveryCases  # noqa: E402
from discord_release_format_cases import DiscordFormatCases  # noqa: E402


class DiscordReleaseTests(DiscordDeliveryCases, DiscordFormatCases, unittest.TestCase):
    def test_linux_selfdev_announcement(self):
        tag = 'selfdev-linux-' + 'ab' * 20
        format_notes = lambda body: MODULE.format_message(tag=tag, name='', body=body, url='https://example.org/download')
        msg = format_notes('## Highlights\n- Captions update as you speak.\n- Configure the push-to-talk key.\n\n<!-- marker -->')
        self.assertIn('**What changed**\n- Captions update as you speak.\n- Configure the push-to-talk key.', msg)
        self.assertIn('curl -fsSL https://jcode.sh/install | bash -s -- --prerelease', msg)
        self.assertTrue(msg.endswith('[Download & release notes](<https://example.org/download>)'))
        self.assertNotIn('marker', msg)
        self.assertNotIn('What changed', format_notes('Older build without highlights.'))
        comparison = 'https://github.com/1jehuang/jcode/compare/' + '0' * 40 + '...' + 'ab' * 20
        self.assertIn(f'[All 19 commits](<{comparison}>)', format_notes(f'## Bundled changes\n\n[View all 19 commits]({comparison})'))
        self.assertLessEqual(len(format_notes('## Highlights\n' + ('- ' + '🙂' * 300 + '\n') * 8).encode('utf-16-le')) // 2, 2000)

    def setUp(self) -> None:
        WebhookHandler.response_status = 200

    def test_checked_in_announcement_validation(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "v-test.json"
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", Path(directory)):
                self.assertIsNone(MODULE.load_announcement("missing"))
                self.assertIsNone(MODULE.load_announcement("../v-test"))
                for value in ([], {}, [""], [4], ["a", {"content": "  "}]):
                    path.write_text(json.dumps(value))
                    with self.subTest(value_type=type(value)), self.assertRaises(RuntimeError):
                        MODULE.load_announcement("v-test")
                sections = ["😀" * 1001, "second"]
                path.write_text(json.dumps(sections))
                self.assertEqual(MODULE.load_announcement("v-test"), sections)
                post = MODULE.format_override(sections, "https://example.test/release")
                self.assertLessEqual(MODULE.utf16_len(post), MODULE.DISCORD_LIMIT)
                self.assertIn("<https://example.test/release>", post)
                path.write_text("not json")
                with self.assertRaises(RuntimeError):
                    MODULE.load_announcement("v-test")

    def test_stale_checked_in_announcement_falls_back_to_release_body(self) -> None:
        import hashlib
        import subprocess
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            discord_dir = root / "discord"
            discord_dir.mkdir()
            changelog_file = root / "v9.0.0.json"
            discord_file = discord_dir / "v9.0.0.json"
            changelog_file.write_text('{"version":"9.0.0","highlights":["Full feature set"]}', encoding="utf-8")

            # 1. Explicit changelog_sha256 mismatch is ignored as stale.
            discord_file.write_text(
                json.dumps({
                    "changelog_sha256": "0" * 64,
                    "messages": ["# jcode v9.0.0\n\nStale single bullet."],
                }),
                encoding="utf-8",
            )
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                self.assertIsNone(MODULE.load_announcement("v9.0.0"))

            # Matching changelog_sha256 is accepted.
            matching_sha = hashlib.sha256(changelog_file.read_bytes()).hexdigest()
            discord_file.write_text(
                json.dumps({
                    "changelog_sha256": matching_sha,
                    "messages": ["# jcode v9.0.0\n\nComplete summary."],
                }),
                encoding="utf-8",
            )
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                self.assertEqual(
                    MODULE.load_announcement("v9.0.0"),
                    ["# jcode v9.0.0\n\nComplete summary."],
                )

            # 2. Legacy plain-list announcement is rejected when git history shows
            # changelog/v9.0.0.json was updated in a strictly newer commit.
            def git(*args: str) -> None:
                subprocess.run(
                    ["git", *args],
                    cwd=root,
                    check=True,
                    capture_output=True,
                    text=True,
                )

            git("init", "-q")
            git("config", "user.name", "Fixture")
            git("config", "user.email", "fixture@example.invalid")
            discord_file.write_text('["# jcode v9.0.0\\n\\nOld summary."]', encoding="utf-8")
            git("add", ".")
            git("commit", "-qm", "initial release notes")
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                self.assertEqual(
                    MODULE.load_announcement("v9.0.0"),
                    ["# jcode v9.0.0\n\nOld summary."],
                )

            # Update only changelog/v9.0.0.json in a newer commit.
            changelog_file.write_text('{"version":"9.0.0","highlights":["Updated full feature set"]}', encoding="utf-8")
            git("add", "v9.0.0.json")
            git("commit", "-qm", "update changelog without updating discord override")
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                self.assertIsNone(MODULE.load_announcement("v9.0.0"))

            # Updating discord override in a newer commit makes it valid again.
            discord_file.write_text('["# jcode v9.0.0\\n\\nUpdated summary."]', encoding="utf-8")
            git("add", "discord/v9.0.0.json")
            git("commit", "-qm", "sync discord override")
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                self.assertEqual(
                    MODULE.load_announcement("v9.0.0"),
                    ["# jcode v9.0.0\n\nUpdated summary."],
                )

    def test_checked_in_discord_announcements_are_valid_and_not_stale(self) -> None:
        if not MODULE.ANNOUNCEMENT_DIR.exists():
            return
        for path in sorted(MODULE.ANNOUNCEMENT_DIR.glob("*.json")):
            tag = path.stem
            with self.subTest(tag=tag):
                messages = MODULE.load_announcement(tag)
                self.assertIsNotNone(
                    messages,
                    f"{path} is stale relative to changelog/{tag}.json; update or remove it",
                )

    def test_announcement_supports_multipart_image_attachments(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            discord_dir = root / "discord"
            discord_dir.mkdir()
            png_path = discord_dir / "v1.0.4-before-after.png"
            png_bytes = b"\x89PNG\r\n\x1a\nfake-png-bytes"
            png_path.write_bytes(png_bytes)
            (discord_dir / "v1.0.4.json").write_text(
                json.dumps(
                    {
                        "messages": [
                            {
                                "content": "## v1.0.4\n\n**Visual & UI**\n- Cleaner header",
                                "attachments": ["v1.0.4-before-after.png"],
                            }
                        ]
                    }
                ),
                encoding="utf-8",
            )
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                parts = MODULE.load_announcement_parts("v1.0.4")
            self.assertIsNotNone(parts)
            assert parts is not None
            self.assertEqual(len(parts), 1)
            self.assertEqual(parts[0][1], [png_path.resolve()])

            body, content_type = MODULE.build_discord_multipart(
                payload={"content": parts[0][0], "allowed_mentions": {"parse": []}},
                attachments=parts[0][1],
            )
            self.assertTrue(content_type.startswith("multipart/form-data; boundary="))
            self.assertIn(b'name="payload_json"', body)
            self.assertIn(b'name="files[0]"; filename="v1.0.4-before-after.png"', body)
            self.assertIn(png_bytes, body)

            # Reject attachment paths that escape changelog/discord/.
            (discord_dir / "v1.0.5.json").write_text(
                json.dumps({"messages": ["hi"], "attachments": ["../escape.png"]}),
                encoding="utf-8",
            )
            with mock.patch.object(MODULE, "ANNOUNCEMENT_DIR", discord_dir):
                with self.assertRaisesRegex(RuntimeError, "escapes"):
                    MODULE.load_announcement_parts("v1.0.5")

    def test_ten_unique_comparisons_need_no_archive(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            images = [Path(tmp) / f"image-{i}.png" for i in range(10)]
            for image in images:
                image.write_bytes(b"tiny png")
            files = MODULE.discord_files(images + [images[0]])
            self.assertEqual([name for name, _ in files], [image.name for image in images])

    def test_real_four_part_release_ships_all_comparisons_in_one_request(self) -> None:
        tag = "v1.10.0"
        release, posts, _, request = self.announcement_http()
        release["html_url"] = f"https://github.com/1jehuang/jcode/releases/tag/{tag}"
        parts = MODULE.load_announcement_parts(tag)
        self.assertEqual(len(parts), 4)
        expected = [path.read_bytes() for _, paths in parts for path in paths]
        self.assertEqual(len(expected), 14)
        with mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request):
            self.assertEqual(self.run_announcement(tag), "1")
            self.assertIsNone(self.run_announcement(tag))
        self.assertEqual(len(posts), 1)
        post = posts[0]
        self.assertIn("# jcode v1.10.0", post["content"])
        self.assertIn(release["html_url"], post["content"])
        self.assertNotIn("(continued)", post["content"])
        self.assertLessEqual(MODULE.utf16_len(post["content"]), MODULE.DISCORD_LIMIT)
        self.assertEqual(post["allowed_mentions"], {"parse": []})
        files = post["files"]
        self.assertEqual(len(files), 10)
        self.assertEqual([data for _, data in files[:-1]], expected[:9])
        with zipfile.ZipFile(io.BytesIO(files[-1][1])) as extra:
            self.assertEqual([extra.read(name) for name in extra.namelist()], expected[9:])

    def test_discover_selfdev_attachments_finds_only_new_images_in_range(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=repo, check=True)
            subprocess.run(["git", "config", "user.name", "Test"], cwd=repo, check=True)

            discord_dir = repo / "changelog" / "discord"
            discord_dir.mkdir(parents=True)
            (discord_dir / "old.png").write_bytes(b"\x89PNG\r\n\x1a\nold")
            subprocess.run(["git", "add", "."], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-q", "-m", "initial"], cwd=repo, check=True)
            prev_sha = subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=repo, text=True
            ).strip()

            (discord_dir / "selfdev-login.png").write_bytes(b"\x89PNG\r\n\x1a\nnew")
            (discord_dir / "notes.json").write_text("{}", encoding="utf-8")
            subprocess.run(["git", "add", "."], cwd=repo, check=True)
            subprocess.run(["git", "commit", "-q", "-m", "ui change"], cwd=repo, check=True)
            head_sha = subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=repo, text=True
            ).strip()

            body = f"Compare: https://github.com/1jehuang/jcode/compare/{prev_sha}...{head_sha}"
            found = MODULE.discover_selfdev_attachments(
                tag=f"selfdev-linux-{head_sha}",
                body=body,
                repo_root=repo,
            )
            self.assertEqual([p.name for p in found], ["selfdev-login.png"])


if __name__ == "__main__":
    unittest.main()
