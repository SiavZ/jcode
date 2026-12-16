# Purpose: Exercise remote gateway completion and rollback handling with synthetic events.
# Invariants: Mocked connections and pairing isolate the check. Only the matching turn can complete and discarded text cannot count as a reply.
# Outbound module/file tree:
# scripts/remote/test_remote_check.py
# ├── external: contextlib [test]
# ├── external: io [test]
# ├── external: unittest [test]
# ├── external: unittest.mock [test]
# └── scripts/remote/remote_check.py
import io
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

if __package__:
    from . import remote_check
else:
    import remote_check


class RemoteCheckTests(unittest.TestCase):
    def probe(self, events):
        output = io.StringIO()
        with patch.object(remote_check, "Gateway") as gateway, \
                patch.object(remote_check, "health", return_value={"status": "ok", "gateway": True}), \
                patch.object(remote_check, "load_or_pair", return_value="token"), \
                patch("sys.argv", ["remote_check", "--host", "host", "--working-dir", "."]), \
                redirect_stdout(output):
            client = gateway.return_value
            client.send.side_effect = [11, 12, 13]
            client.events.return_value = iter([
                {"type": "done", "id": 11},
                {"type": "history", "id": 99, "messages": ["unrelated"]},
                {"type": "history", "id": 12, "messages": []},
                *events,
            ])
            status = remote_check.main()
        self.assertIn("history - 0 msgs", output.getvalue())
        return status, output.getvalue()

    def test_unrelated_completion_cannot_mask_failure(self):
        status, output = self.probe([
            {"type": "text_delta", "text": "partial"},
            {"type": "done", "id": 12},
            {"type": "error", "id": 13, "message": "turn failed"},
        ])
        self.assertEqual(status, 1)
        self.assertIn("turn failed", output)

    def test_only_corrected_reply_is_reported(self):
        status, output = self.probe([
            {"type": "error", "id": 99},
            {"type": "text_delta", "text": "discard"},
            {"type": "text_replace", "text": "discard too"},
            {"type": "retry_rollback"},
            {"type": "text_delta", "text": "result: α"},
            {"type": "text_suffix_replace", "old_text": "α", "new_text": "β"},
            {"type": "text_suffix_replace", "old_text": "α", "new_text": "stale"},
            {"type": "done", "id": 13},
        ])
        self.assertEqual(status, 0)
        self.assertIn("--- remote reply ---\nresult: β\n", output)

    def test_discarded_text_does_not_count_as_reply(self):
        for event in [{"type": "retry_rollback"}, {"type": "text_replace", "text": ""}]:
            status, _ = self.probe([
                {"type": "text_delta", "text": "discard"},
                event,
                {"type": "done", "id": 13},
            ])
            self.assertEqual(status, 1)


if __name__ == "__main__":
    unittest.main()
