# Purpose: Test what a preview, self-dev or stable message contains.
# Invariants: The cases run through DiscordReleaseTests and not on their own.
# Outbound module/file tree:
# scripts/discord_release_format_cases.py
# ├── external: git [test]
# ├── external: json [test]
# ├── external: re [test]
# └── scripts/discord_release_test_support.py
"""Message format cases for test_post_discord_release.py."""

from __future__ import annotations

import json
import re

from discord_release_test_support import MODULE


class DiscordFormatCases:
    """What a preview, self-dev or stable message contains."""

    def test_preview_is_commit_list_with_single_link(self) -> None:
        body = (
            "## What changed\n\n5 commits since **v0.9**.\n\n"
            "[Full comparison](https://example.test/compare/a...b)\n\n"
            "**Highlights from commit titles**\n\n- Highlight only\n\n"
            "## Commits\n\n"
            "- [abc12345](https://example.test/commit/abc12345) Fix picker\n"
            "- [def67890](https://example.test/commit/def67890) feat: see https://x.test/y\n"
            "\n## First-time preview setup\nDO NOT INCLUDE\n"
        )
        message = MODULE.format_message(
            tag="v1.0.0-preview.12", name="Preview", body=body,
            url="https://example.test/releases/preview.12",
        )
        self.assertEqual(message, (
            "**jcode v1.0.0-preview.12** (preview) https://example.test/releases/preview.12\n"
            "- Fix picker\n- feat: see <https://x.test/y>"))
        self.assertEqual(len(re.findall(r"(?<!<)https?://", message)), 1)

    def test_preview_without_commits_is_header_only(self) -> None:
        for body in ("", "@everyone legacy notes", "## What changed\n\n"):
            with self.subTest(body=body):
                message = MODULE.format_message(
                    tag="v1.0.0-preview.12", name="Preview", body=body,
                    url="https://example.test/preview",
                )
                self.assertEqual(message, "**jcode v1.0.0-preview.12** (preview) https://example.test/preview")

    def test_preview_long_commit_list_is_truncated(self) -> None:
        for url in ("https://example.test/preview", "https://example.test/" + "x" * 10_000):
            with self.subTest(url_length=len(url)):
                body = "## Commits\n" + "- [abcdef12](https://e.test/c) Fix picker\n" * 5_000
                message = MODULE.format_message(
                    tag="v1.0.0-preview.12", name="Preview", body=body, url=url)
                self.assertLessEqual(len(message), MODULE.DISCORD_LIMIT)
                self.assertRegex(message, r"\n… \d+ more$")
                self.assertEqual(len(re.findall(r"(?<!<)https?://", message)), 1)

    def test_formats_release_and_removes_platform_availability(self) -> None:
        body = """## Highlights

Fast startup.

<!-- jcode-platform-availability:start -->
## Platform availability
- Linux: available
<!-- jcode-platform-availability:end -->
"""
        message = MODULE.format_message(
            tag="v0.52.0",
            name="v0.52.0",
            body=body,
            url="https://example.test/releases/v0.52.0",
        )
        self.assertEqual(message, "## v0.52.0\n## Highlights\n\nFast startup.")

    def test_truncates_to_discord_limit_and_keeps_release_link(self) -> None:
        url = "https://example.test/releases/v0.52.0"
        message = MODULE.format_message(
            tag="v0.52.0", name="A large release", body="x" * 3_000, url=url
        )
        self.assertLessEqual(len(message), MODULE.DISCORD_LIMIT)
        self.assertTrue(message.endswith(f"… (full notes: <{url}>)"))

    def test_marker_is_tag_specific(self) -> None:
        body = "notes\n\n<!-- jcode-discord-announced:v0.52.0 -->\n"
        self.assertTrue(MODULE.already_announced(body, "v0.52.0"))
        self.assertFalse(MODULE.already_announced(body, "v0.53.0"))

    def test_linux_selfdev_includes_all_highlights_bundled_commits_and_clean_text(self) -> None:
        base = "0" * 40
        sha = "ab" * 20
        tag = f"selfdev-linux-{sha}"
        compare = f"https://github.com/1jehuang/jcode/compare/{base}...{sha}"
        long_highlight = (
            "Antigravity: support reasoning effort switching (low/medium/high/xhigh/swarm) "
            "via sibling model tiers, default to gemini-4-neon-low, and present Google login "
            "with pooled Gemini, Argon, and Claude quota bars"
        )
        body = (
            f"Portable Linux x86_64 self-dev build of {sha}.\n\n"
            "## Highlights\n\n"
            f"- {long_highlight}\n"
            r"- TUI &amp; diagnostics: \`jcode login\` &amp; auth\_remote improvements @everyone https://example.test/doc" + "\n"
            "- Third highlight\n"
            "- Fourth highlight\n"
            "- Fifth highlight that must not be dropped\n"
            "- Sixth highlight also preserved\n\n"
            "## Bundled changes\n\n"
            f"[View all 14 commits]({compare})\n"
            "- Fifth highlight that must not be dropped\n"
            "- Add scriptable --api-key and --api-key-env login flags\n"
            "- Fix auth\\_remote &amp; model picker ranking\n"
            "- … and 11 more commits in the comparison above.\n"
        )
        msg = MODULE.format_message(
            tag=tag, name="", body=body, url="https://example.org/download"
        )
        self.assertLessEqual(MODULE.utf16_len(msg), MODULE.DISCORD_LIMIT)
        self.assertIn(long_highlight, msg)
        self.assertIn("TUI & diagnostics: `jcode login` & auth_remote improvements ＠everyone <https://example.test/doc>", msg)
        self.assertNotIn("&amp;", msg)
        self.assertNotIn(r"\`", msg)
        self.assertNotIn(r"\_", msg)
        self.assertIn("- Fifth highlight that must not be dropped", msg)
        self.assertIn("- Sixth highlight also preserved", msg)
        self.assertIn("**Bundled commits (14)**", msg)
        self.assertIn("- Add scriptable --api-key and --api-key-env login flags", msg)
        self.assertIn("- Fix auth_remote & model picker ranking", msg)
        # Duplicate bundled commit matching a highlight should not be repeated.
        self.assertEqual(msg.count("Fifth highlight that must not be dropped"), 1)
        self.assertIn("- … and 11 more commits", msg)
        self.assertTrue(msg.endswith(f"[Download & release notes](<https://example.org/download>) · [All 14 commits](<{compare}>)"))

    def test_stable_message_strips_discord_markers_and_truncates_utf16_on_line_boundary(self) -> None:
        url = "https://github.com/1jehuang/jcode/releases/tag/v1.0.9"
        body = (
            "### Highlights\n"
            "- Feature A 🙂\n\n"
            "<!-- jcode-discord-part:v1.0.9:deadbeef:1:sent:123 -->\n"
            "<!-- jcode-discord-announced:v1.0.9 -->\n"
        )
        short = MODULE.format_message(tag="v1.0.9", name="v1.0.9", body=body, url=url)
        self.assertNotIn("jcode-discord-", short)
        self.assertIn("- Feature A 🙂", short)

        long_body = "\n".join(f"- Bullet {i}: " + ("🙂" * 40) for i in range(40))
        truncated = MODULE.format_message(tag="v1.0.9", name="v1.0.9", body=long_body, url=url)
        self.assertLessEqual(MODULE.utf16_len(truncated), MODULE.DISCORD_LIMIT)
        self.assertTrue(truncated.endswith(f"\n… (full notes: <{url}>)"))
        # Should end on a full bullet line before the suffix, not mid-emoji/mid-bullet.
        before_suffix = truncated.removesuffix(f"\n… (full notes: <{url}>)")
        self.assertTrue(before_suffix.endswith("🙂" * 40))

    def test_visual_bullets_have_individual_discord_comparisons(self) -> None:
        for path in MODULE.ANNOUNCEMENT_DIR.parent.glob("v*.json"):
            # Do not retroactively require comparisons for published releases.
            version = re.fullmatch(r"v(\d+)\.(\d+)\.(\d+)", path.stem)
            if not version or tuple(map(int, version.groups())) <= (1, 8, 0):
                continue
            bullets = json.loads(path.read_text(encoding="utf-8")).get("visual_ui", [])
            if not bullets:
                continue
            with self.subTest(tag=path.stem):
                parts = MODULE.load_announcement_parts(path.stem)
                self.assertIsNotNone(parts, "Visual & UI requires a current Discord announcement")
                posted = []
                images = set()
                for content, attachments in parts:
                    items = [line[2:] for line in content.splitlines()
                             if line.startswith("- ") and line[2:] in bullets]
                    if not items:
                        continue
                    posted.extend(items)
                    pngs = [file for file in attachments if file.suffix == ".png"]
                    self.assertEqual(len(pngs), len(items),
                                     "Attach one before/after PNG per Visual & UI bullet on its message")
                    images.update(file.read_bytes() for file in pngs)
                self.assertEqual(posted, bullets, "Copy visual bullets verbatim in changelog order")
                self.assertEqual(len(images), len(bullets), "Do not reuse a comparison across bullets")

    def test_preview_unescapes_markdown_escapes_while_wrapping_urls(self) -> None:
        body = (
            "## Commits\n\n"
            r"- [abc12345](https://example.test/c) Fix \`--provider\` and foo\_bar \[beta\] \(see https://x.test/y\)"
            "\n"
        )
        msg = MODULE.format_message(
            tag="v1.0.0-preview.99",
            name="Preview",
            body=body,
            url="https://example.test/releases/preview.99",
        )
        self.assertIn("- Fix `--provider` and foo_bar [beta] (see <https://x.test/y>)", msg)
        self.assertNotIn(r"\`", msg)
        self.assertNotIn(r"\_", msg)
        self.assertNotIn(r"\[", msg)

    def test_stable_full_changelog_url_is_wrapped_to_suppress_embeds(self) -> None:
        body = (
            "### Fixes\n\n- Fix a bug.\n\n"
            "**Full changelog**: https://github.com/1jehuang/jcode/compare/v1.0.1...v1.0.3\n"
        )
        msg = MODULE.format_message(
            tag="v1.0.3",
            name="v1.0.3",
            body=body,
            url="https://github.com/1jehuang/jcode/releases/tag/v1.0.3",
        )
        self.assertIn(
            "**Full changelog**: <https://github.com/1jehuang/jcode/compare/v1.0.1...v1.0.3>",
            msg,
        )

    def test_selfdev_single_commit_link_and_word_safe_truncation(self) -> None:
        sha = "c" * 40
        prev = "d" * 40
        tag = f"selfdev-linux-{sha}"
        body = (
            "## Highlights\n\n"
            "- " + " ".join(f"`token-{i}`" for i in range(60)) + "\n\n"
            "## Bundled changes\n\n"
            f"[View all 1 commit](https://github.com/1jehuang/jcode/compare/{prev}...{sha})\n"
            "- fix: single commit\n"
        )
        msg = MODULE.format_message(
            tag=tag,
            name=tag,
            body=body,
            url=f"https://github.com/1jehuang/jcode/releases/tag/{tag}",
        )
        self.assertIn(
            f"[1 commit](<https://github.com/1jehuang/jcode/compare/{prev}...{sha}>)",
            msg,
        )
        highlight_line = msg.split("**What changed**\n", 1)[1].splitlines()[0]
        self.assertEqual(highlight_line.count("`") % 2, 0)
        self.assertNotRegex(highlight_line, r"token-\d*…$")

        # Pre-truncated legacy GitHub body with an unclosed backtick before ellipsis stays balanced.
        legacy = MODULE.clean_selfdev_bullet(r"providers (\`https\`, \`grok-buil…")
        self.assertEqual(legacy, "providers (`https`…")
        self.assertEqual(legacy.count("`") % 2, 0)

    def test_selfdev_header_includes_version_from_title_or_cargo_toml(self) -> None:
        sha = "1" * 40
        tag = f"selfdev-linux-{sha}"
        url = f"https://github.com/1jehuang/jcode/releases/tag/{tag}"
        msg = MODULE.format_message(
            tag=tag,
            name=f"jcode v1.0.3-dev · Linux prerelease · {sha[:9]}",
            body="## Highlights\n- Stream thoughts live\n",
            url=url,
        )
        self.assertEqual(msg.splitlines()[0], "## jcode v1.0.3-dev · Linux prerelease")

        # When title has no version, fall back to Cargo.toml at the commit SHA.
        head_sha = MODULE.subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        head_tag = f"selfdev-linux-{head_sha}"
        head_msg = MODULE.format_message(
            tag=head_tag,
            name=f"jcode Linux prerelease · {head_sha[:9]}",
            body="## Highlights\n- Stream thoughts live\n",
            url=f"https://github.com/1jehuang/jcode/releases/tag/{head_tag}",
        )
        self.assertRegex(
            head_msg.splitlines()[0],
            r"^## jcode v\d+\.\d+\.\d+-dev · Linux prerelease$",
        )

    def test_selfdev_splits_visual_and_non_visual_highlights(self) -> None:
        sha = "2" * 40
        tag = f"selfdev-linux-{sha}"
        msg = MODULE.format_message(
            tag=tag,
            name=f"jcode v1.0.3-dev · Linux prerelease · {sha[:9]}",
            body=(
                "## Highlights\n"
                "- Unify collapsible OAuth progress card in the TUI onboarding flow\n"
                "- Stream Gemini thought summaries live over SSE\n"
            ),
            url=f"https://github.com/1jehuang/jcode/releases/tag/{tag}",
        )
        self.assertIn("**Visual & UI**\n- Unify collapsible OAuth progress card", msg)
        self.assertIn("**What changed**\n- Stream Gemini thought summaries live over SSE", msg)

    def test_digest_has_no_dangling_section_heading(self) -> None:
        body = "### Highlights\n- A complete bullet\n\n### Fixes\n\n- " + "🙂" * 3000
        text = MODULE.format_message(tag="v1", name="v1", body=body, url="https://example.test/v1")
        self.assertIn("A complete bullet", text)
        self.assertNotIn("### Fixes", text)
        self.assertLessEqual(MODULE.utf16_len(text), MODULE.DISCORD_LIMIT)
