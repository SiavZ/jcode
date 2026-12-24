# Purpose: Test one post, one receipt and no duplicate after a failure.
# Invariants: The cases run through DiscordReleaseTests and not on their own.
# Outbound module/file tree:
# scripts/discord_release_delivery_cases.py
# ├── external: email [test]
# ├── external: http [test]
# ├── external: io [test]
# ├── external: json [test]
# ├── external: threading [test]
# ├── external: unittest [test]
# ├── external: urllib [test]
# └── scripts/discord_release_test_support.py
"""Delivery and duplicate-prevention cases for test_post_discord_release.py."""

from __future__ import annotations

import io
from email import policy
from email.parser import BytesParser
import json
from http.server import ThreadingHTTPServer
import threading
import urllib.error
from unittest import mock

from discord_release_test_support import MODULE, WebhookHandler


class DiscordDeliveryCases:
    """One post, one receipt, and no duplicate after a failure."""

    def announcement_http(self, *, fail_receipt=False, fail_delivery=False, fail_pending=False):
        release = {"id": 100, "body": "notes", "html_url": "https://example.test/v-test"}
        posts = []
        patches = []

        def request(req, timeout):
            if "discord.test" in req.full_url:
                self.assertIn("wait=true", req.full_url)
                self.assertIn(":pending -->", release["body"])
                content_type = req.get_header("Content-type")
                if content_type.startswith("multipart/form-data"):
                    raw = f"Content-Type: {content_type}\r\n\r\n".encode() + req.data
                    form = BytesParser(policy=policy.default).parsebytes(raw)
                    payload, *files = form.iter_parts()
                    data = json.loads(payload.get_payload(decode=True))
                    data["files"] = [(f.get_filename(), f.get_payload(decode=True)) for f in files]
                    posts.append(data)
                else:
                    posts.append(json.loads(req.data))
                if fail_delivery:
                    raise urllib.error.URLError("response lost: private-webhook-token")
                # Simulate a concurrent human edit while Discord is in flight.
                release["body"] += "\nhuman edit"
                result = {"id": str(len(posts))}
            elif req.method == "PATCH":
                body = json.loads(req.data)["body"]
                if fail_pending and "pending" in body:
                    raise urllib.error.URLError("pending write failed")
                if fail_receipt and "sent:" in body:
                    raise urllib.error.URLError("receipt write failed")
                patches.append(body)
                release["body"] = body
                result = dict(release)
            else:
                result = dict(release)
            return io.BytesIO(json.dumps(result).encode())

        return release, posts, patches, request

    def run_announcement(self, tag="v-test"):
        return MODULE.announce_release(repository="owner/repo", tag=tag, token="fake",
                                       webhook_url="https://discord.test/webhook")

    def test_sections_share_one_http_post_and_one_receipt(self) -> None:
        release, posts, patches, request = self.announcement_http()
        parts = [("### Visual & UI\n- first", []), ("### Visual & UI (continued)\n- second", []),
                 ("### Fixes\n- third", [])]
        with (mock.patch.object(MODULE, "load_announcement_parts", return_value=parts),
              mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request)):
            self.assertEqual(self.run_announcement(), "1")
            self.assertEqual(posts, [{"content": "### Visual & UI\n- first\n- second\n\n### Fixes\n- third",
                                      "allowed_mentions": {"parse": []}}])
            self.assertEqual(len(patches), 2)
            self.assertIn("human edit", patches[-1])
            self.assertIn("sent:1", release["body"])
            self.assertEqual(len(MODULE.delivery_records(release["body"], "v-test")), 1)
            self.assertIn(MODULE.announcement_marker("v-test"), release["body"])
            self.assertIsNone(self.run_announcement())
            # A lost final marker is safe: the confirmed receipt remains.
            release["body"] = release["body"].replace(MODULE.announcement_marker("v-test"), "")
            self.run_announcement()
            self.assertEqual(len(posts), 1)
            self.assertIn(MODULE.announcement_marker("v-test"), release["body"])

    def test_pending_checkpoint_blocks_duplicates_after_uncertain_delivery(self) -> None:
        for failure in ("receipt", "delivery"):
            release, posts, _, request = self.announcement_http(
                fail_receipt=failure == "receipt", fail_delivery=failure == "delivery")
            with (self.subTest(failure=failure),
                  mock.patch.object(MODULE, "load_announcement_parts", return_value=[("first", []), ("second", [])]),
                  mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request),
                  mock.patch("sys.stderr", new_callable=io.StringIO) as stderr):
                if failure == "delivery":
                    with self.assertRaisesRegex(RuntimeError, "delivery or receipt uncertain") as failure_info:
                        self.run_announcement()
                    self.assertNotIn("private-webhook-token", str(failure_info.exception))
                else:
                    self.assertEqual(self.run_announcement(), "1")
                    self.assertIn("delivery or receipt uncertain", stderr.getvalue())
                self.assertNotIn("private-webhook-token", stderr.getvalue())
                self.assertIn("pending", release["body"])
                with self.assertRaisesRegex(RuntimeError, "Reconcile manually"):
                    self.run_announcement()
                self.assertEqual(len(posts), 1)
                self.assertNotIn(MODULE.announcement_marker("v-test"), release["body"])

    def test_pending_write_failure_never_sends(self) -> None:
        _, posts, _, request = self.announcement_http(fail_pending=True)
        with (mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request),
              self.assertRaises(urllib.error.URLError)):
            self.run_announcement()
        self.assertEqual(posts, [])

    def test_changed_manifest_refuses_resume(self) -> None:
        release, posts, patches, request = self.announcement_http()
        with mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request):
            with mock.patch.object(MODULE, "load_announcement_parts", return_value=[("first", [])]):
                self.run_announcement()
            release["body"] = patches[0]
            with (mock.patch.object(MODULE, "load_announcement_parts", return_value=[("changed", [])]),
                  self.assertRaisesRegex(RuntimeError, "content changed")):
                self.run_announcement()
        self.assertEqual(len(posts), 1)

    def test_incomplete_legacy_release_never_restarts_as_one_post(self) -> None:
        release, posts, patches, request = self.announcement_http()
        release["body"] += "\n" + MODULE.multipart_marker("v-test", "oldhash", 1, "sent:123")
        release["body"] += "\n" + MODULE.multipart_marker("v-test", "oldhash", 2, "pending")
        with (mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request),
              self.assertRaisesRegex(RuntimeError, "Reconcile manually")):
            self.run_announcement()
        self.assertEqual((posts, patches), ([], []))

    def test_preview_announcement_requires_public_prerelease(self) -> None:
        for flags in ({"draft": True, "prerelease": True},
                      {"draft": False, "prerelease": False}):
            with (self.subTest(flags=flags),
                  mock.patch.object(MODULE, "fetch_release", return_value=flags),
                  mock.patch.object(MODULE, "post_to_discord") as post,
                  self.assertRaises(RuntimeError)):
                MODULE.announce_release(repository="owner/repo", tag="v1.0.0-preview.12",
                                        token="token", webhook_url="https://discord.test/webhook")
            post.assert_not_called()

    def test_preview_reuses_tag_specific_duplicate_prevention(self) -> None:
        tag = "v1.0.0-preview.12"
        release = {"draft": False, "prerelease": True,
                   "body": MODULE.announcement_marker(tag)}
        with (mock.patch.object(MODULE, "fetch_release", return_value=release),
              mock.patch.object(MODULE, "post_to_discord") as post):
            self.assertIsNone(MODULE.announce_release(repository="owner/repo", tag=tag,
                              token="token", webhook_url="https://discord.test/webhook"))
        post.assert_not_called()

    def test_posts_with_wait_and_disables_mentions(self) -> None:
        server = ThreadingHTTPServer(("127.0.0.1", 0), WebhookHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            result = MODULE.post_to_discord(
                webhook_url=f"http://127.0.0.1:{server.server_port}/webhook?thread_id=1&wait=false",
                content="Release @everyone",
            )
        finally:
            server.shutdown()
            thread.join()
            server.server_close()

        self.assertEqual(result["id"], "discord-message-123")
        self.assertIn("thread_id=1", WebhookHandler.request_path)
        self.assertIn("wait=true", WebhookHandler.request_path)
        self.assertNotIn("wait=false", WebhookHandler.request_path)
        self.assertEqual(
            WebhookHandler.payload,
            {"content": "Release @everyone", "allowed_mentions": {"parse": []}},
        )

    def test_rejected_webhook_raises_http_error(self) -> None:
        WebhookHandler.response_status = 400
        server = ThreadingHTTPServer(("127.0.0.1", 0), WebhookHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with self.assertRaisesRegex(
                urllib.error.HTTPError, "HTTP Error 400"
            ) as raised:
                MODULE.post_to_discord(
                    webhook_url=f"http://127.0.0.1:{server.server_port}/webhook",
                    content="Release",
                )
            raised.exception.close()
        finally:
            server.shutdown()
            thread.join()
            server.server_close()

    def test_announce_skips_an_existing_marker(self) -> None:
        release = {
            "id": 52,
            "name": "v0.52.0",
            "body": "notes\n<!-- jcode-discord-announced:v0.52.0 -->",
            "html_url": "https://example.test/v0.52.0",
            "draft": False,
        }
        with (
            mock.patch.object(MODULE, "fetch_release", return_value=release),
            mock.patch.object(MODULE, "post_to_discord") as post,
        ):
            result = MODULE.announce_release(
                repository="owner/repo",
                tag="v0.52.0",
                token="token",
                webhook_url="https://discord.test/webhook",
            )
        self.assertIsNone(result)
        post.assert_not_called()

    def test_announce_rejects_draft_release(self) -> None:
        release = {
            "id": 53,
            "name": "v0.53.0",
            "body": "notes",
            "html_url": "https://example.test/v0.53.0",
            "draft": True,
        }
        with (
            mock.patch.object(MODULE, "fetch_release", return_value=release),
            mock.patch.object(MODULE, "post_to_discord") as post,
            self.assertRaisesRegex(RuntimeError, "draft release"),
        ):
            MODULE.announce_release(
                repository="owner/repo",
                tag="v0.53.0",
                token="token",
                webhook_url="https://discord.test/webhook",
            )
        post.assert_not_called()

    def test_announce_refetches_before_writing_marker(self) -> None:
        release, posts, patches, request = self.announcement_http()
        with mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request):
            self.assertEqual(self.run_announcement("v0.54.0"), "1")
        self.assertEqual(len(posts), 1)
        self.assertEqual(posts[0]["content"], "## v0.54.0\nnotes")
        self.assertIn("human edit", release["body"])
        self.assertNotIn("pending", release["body"])
        self.assertIn(MODULE.announcement_marker("v0.54.0"), patches[-1])

    def test_long_stable_release_posts_one_digest_and_link(self) -> None:
        url = "https://github.com/1jehuang/jcode/releases/tag/v0.96.0"
        body = (
            "### Highlights\n\n"
            + "\n".join(f"- Highlight item {i}: " + ("important detail " * 10) for i in range(8))
            + "\n\n### Fixes\n\n"
            + "\n".join(f"- Fix item {i}: " + ("bugfix explanation " * 10) for i in range(10))
            + "\n\n**Full changelog**: https://github.com/1jehuang/jcode/compare/v0.95.0...v0.96.0\n"
        )
        release, posts, _, request = self.announcement_http()
        release["body"] = body
        release["name"] = "v0.96.0"
        release["html_url"] = url
        with mock.patch.object(MODULE.urllib.request, "urlopen", side_effect=request):
            self.assertEqual(self.run_announcement("v0.96.0"), "1")
            self.assertIsNone(self.run_announcement("v0.96.0"))
        self.assertEqual(len(posts), 1)
        content = posts[0]["content"]
        self.assertLessEqual(MODULE.utf16_len(content), MODULE.DISCORD_LIMIT)
        self.assertIn("Highlight item 0:", content)
        self.assertTrue(content.endswith(f"\n… (full notes: <{url}>)"))
        self.assertIn(MODULE.announcement_marker("v0.96.0"), release["body"])
