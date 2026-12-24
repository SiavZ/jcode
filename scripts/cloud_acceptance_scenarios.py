# Purpose: Hold the cloud handoff acceptance scenarios that drive one CloudTUI.
# Invariants: A scenario fails by raising an error.
# Outbound module/file tree:
# scripts/cloud_acceptance_scenarios.py
# └── external: json [runtime]
"""The cloud handoff acceptance scenarios; each one drives a CloudTUI."""

import json


def idle_round_trip(t):
    t.send("acceptance original laptop prompt")
    t.wait_text("[model] ack")
    t.discover_session()
    for cycle in (1, 2):
        # Coordinated migrations deliberately reject individual member returns.
        # Exercise the supported ungrouped round trip, including real SSH,
        # ownership transfer, reattachment and both directions of workspace edits.
        t.go_cloud(session_only=True)
        (t.cloud_repo / f"cloud-{cycle}.txt").write_text(f"cloud work {cycle}\n")
        (t.repo / f"local-{cycle}.txt").write_text(f"concurrent local work {cycle}\n")
        t.go_local()
        assert (t.repo / f"cloud-{cycle}.txt").read_text() == f"cloud work {cycle}\n"
        assert (t.repo / f"local-{cycle}.txt").exists()
        assert t.session().get("migration_epoch") == cycle * 2
    last = json.dumps(t.records()[-1]["messages"])
    assert "acceptance original laptop prompt" in last


def midturn_auto_poke(t):
    t.held_turn("poke", todo=True)
    todos = json.loads((t.root / "local-home/todos" / (t.sid + ".json")).read_text())
    assert any(todo["id"] == "acceptance-open" and todo["status"] == "in_progress" for todo in todos)
    t.prepare_while_held()
    start = len(t.records())
    t.release("poke")
    t.await_cloud(start)
    assert (t.root / "cloud-home/todos" / (t.sid + ".json")).exists()


def cancel_prepared(t):
    t.held_turn("cancel")
    t.prepare_while_held()
    t.send("/cloud cancel")
    t.wait_text("Pending cloud handoff canceled.")
    t.release("cancel")
    t.wait_text("[model] ack")
    t.send("still working locally after cancel")
    t.wait_request("still working locally after cancel")
    assert not t.lease().get("away_host")
    assert not t.session().get("migration_epoch", 0)


def draft_preserved(t):
    t.held_turn("draft")
    t.prepare_while_held()
    t.send("my unsent acceptance draft", submit=False)
    t.release("draft")
    t.wait_text("composer draft would be lost")
    assert not t.lease().get("away_host")
    t.tmux("send-keys", "-t", "acceptance", "Enter")
    t.wait_request("my unsent acceptance draft")
    assert not t.session().get("migration_epoch", 0)


def prepare_outage_retry(t):
    t.send("before SSH outage")
    t.wait_text("[model] ack")
    t.discover_session()
    (t.control / "ssh-fail").touch()
    t.send("/cloud")
    t.wait_text("Injected acceptance SSH outage")
    assert not t.lease().get("away_host")
    (t.control / "ssh-fail").unlink()
    t.go_cloud()


def transfer_outage_retry(t):
    t.held_turn("outage")
    t.prepare_while_held()
    (t.control / "ssh-fail").touch()
    t.release("outage")
    t.wait_text("Injected acceptance SSH outage")
    assert not t.lease().get("away_host")
    assert not t.session().get("migration_epoch", 0)
    (t.control / "ssh-fail").unlink()
    t.go_cloud()


def destination_binary_retry(t):
    t.send("check destination compatibility")
    t.wait_text("[model] ack")
    t.discover_session()
    t.wait_idle()
    for fault, expected in (("binary-missing", "could not start"), ("binary-legacy", "too old for cloud handoff")):
        marker = t.control / fault
        marker.touch()
        t.send("/cloud")
        t.wait_text(expected)
        assert not t.lease().get("away_host")
        assert not t.session().get("migration_epoch", 0)
        marker.unlink()
    t.go_cloud()


SCENARIOS = {
    "idle_round_trip": idle_round_trip,
    "midturn_auto_poke": midturn_auto_poke,
    "cancel_prepared": cancel_prepared,
    "draft_preserved": draft_preserved,
    "prepare_outage_retry": prepare_outage_retry,
    "transfer_outage_retry": transfer_outage_retry,
    "destination_binary_retry": destination_binary_retry,
}
