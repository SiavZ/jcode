# Purpose: Read and write the campaign manifest and the result of each task.
# Invariants: The JSONL result file is always rewritten from the manifest.
# Outbound module/file tree:
# scripts/terminal_bench_records.py
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# └── external: typing [runtime]
"""Campaign manifest and per-task results of a Terminal-Bench campaign."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

PINNED_KEYS = [
    "runner_script",
    "model",
    "reasoning_effort",
    "service_tier",
    "binary_path",
    "binary_sha256",
    "openai_auth_path",
    "dataset",
    "path",
    "attempts_per_task",
    "n_concurrent",
    "timeout_multiplier",
]


def ensure_manifest(campaign_dir: Path, settings: dict[str, Any]) -> dict[str, Any]:
    manifest_path = campaign_dir / "campaign.json"
    if manifest_path.exists():
        manifest = json.loads(manifest_path.read_text())
        mismatches: list[str] = []
        for key in PINNED_KEYS:
            if manifest.get(key) != settings.get(key):
                mismatches.append(f"{key}: existing={manifest.get(key)!r} current={settings.get(key)!r}")
        if mismatches:
            raise SystemExit(
                "Campaign settings drift detected. Refusing to mix incompatible runs in one campaign:\n- "
                + "\n- ".join(mismatches)
            )
        return manifest

    manifest = dict(settings)
    manifest["tasks_run"] = []
    manifest["notes"] = [
        "This campaign is intended to preserve coherent sequential Harbor runs for later leaderboard assembly."
    ]
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    return manifest


def load_manifest(campaign_dir: Path) -> dict[str, Any]:
    return json.loads((campaign_dir / "campaign.json").read_text())


def write_results_jsonl(campaign_dir: Path, records: list[dict[str, Any]]) -> None:
    results_jsonl = campaign_dir / "results.jsonl"
    with results_jsonl.open("w", encoding="utf-8") as f:
        for record in records:
            f.write(json.dumps(record) + "\n")


def append_result(campaign_dir: Path, record: dict[str, Any]) -> None:
    manifest_path = campaign_dir / "campaign.json"
    manifest = json.loads(manifest_path.read_text())
    existing = manifest.setdefault("tasks_run", [])
    replaced = False
    for idx, item in enumerate(existing):
        if item.get("task_name") == record.get("task_name") and item.get("job_name") == record.get("job_name"):
            if item == record:
                return
            existing[idx] = record
            replaced = True
            break

    if not replaced:
        existing.append(record)

    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    write_results_jsonl(campaign_dir, existing)


def collect_trial_results(job_dir: Path) -> list[dict[str, Any]]:
    trial_results: list[dict[str, Any]] = []
    for result_path in sorted(job_dir.glob("*__*/result.json")):
        payload = json.loads(result_path.read_text())
        verifier_result = payload.get("verifier_result") or {}
        rewards = verifier_result.get("rewards") or {}
        exception_info = payload.get("exception_info") or {}
        agent_result = payload.get("agent_result") or {}
        metadata = agent_result.get("metadata") or {}
        trial_results.append(
            {
                "task_name": payload["task_name"],
                "trial_name": payload["trial_name"],
                "reward": rewards.get("reward"),
                "exception_type": exception_info.get("exception_type"),
                "exception_message": exception_info.get("exception_message"),
                "agent_return_code": metadata.get("return_code"),
                "started_at": payload.get("started_at"),
                "finished_at": payload.get("finished_at"),
                "result_path": str(result_path),
            }
        )
    return trial_results


def summarize_job(job_result_path: Path, trial_results: list[dict[str, Any]]) -> dict[str, Any]:
    payload = json.loads(job_result_path.read_text())
    rewards = [trial.get("reward") for trial in trial_results]
    numeric_rewards = [r for r in rewards if isinstance(r, (int, float))]
    return {
        "job_result_path": str(job_result_path),
        "n_total_trials": payload.get("n_total_trials"),
        "job_started_at": payload.get("started_at"),
        "job_finished_at": payload.get("finished_at"),
        "trial_names": [trial["trial_name"] for trial in trial_results],
        "rewards": rewards,
        "mean_reward": (sum(numeric_rewards) / len(numeric_rewards)) if numeric_rewards else None,
        "trial_results": trial_results,
    }


def has_strict_numeric_trials(record: dict[str, Any], required: int) -> bool:
    trial_results = record.get("trial_results") or []
    numeric_rewards = [
        trial.get("reward")
        for trial in trial_results
        if isinstance(trial.get("reward"), (int, float))
    ]
    return len(numeric_rewards) >= required


def completed_recorded_jobs(campaign_dir: Path) -> dict[str, dict[str, Any]]:
    manifest = load_manifest(campaign_dir)
    required = int(manifest.get("attempts_per_task") or 1)
    out: dict[str, dict[str, Any]] = {}
    for item in manifest.get("tasks_run", []):
        mean_reward = item.get("mean_reward")
        if (
            item.get("status") == "completed"
            and item.get("task_name")
            and isinstance(mean_reward, (int, float))
            and has_strict_numeric_trials(item, required)
        ):
            out[item["task_name"]] = item
    return out


def adopt_existing_job(campaign_dir: Path, task: str, task_jobs_dir: Path, required_attempts: int) -> dict[str, Any] | None:
    for job_dir in sorted([p for p in task_jobs_dir.iterdir() if p.is_dir()], reverse=True):
        job_result_path = job_dir / "result.json"
        if not job_result_path.exists():
            continue
        trial_results = collect_trial_results(job_dir)
        if not trial_results:
            continue
        numeric_rewards = [t.get("reward") for t in trial_results if isinstance(t.get("reward"), (int, float))]
        if len(numeric_rewards) < required_attempts:
            continue
        record = {
            "task_name": task,
            "job_name": job_dir.name,
            "jobs_dir": str(task_jobs_dir),
            "status": "completed",
            **summarize_job(job_result_path, trial_results),
        }
        append_result(campaign_dir, record)
        return record
    return None
