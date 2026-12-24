#!/usr/bin/env python3
# Purpose: Run Terminal-Bench tasks as one campaign and keep the results together.
# Invariants: A campaign refuses to continue when its pinned settings changed.
# Outbound module/file tree:
# scripts/run_terminal_bench_campaign.py
# ├── external: argparse [runtime]
# ├── external: concurrent [runtime]
# ├── external: datetime [runtime]
# ├── external: git [runtime]
# ├── external: hashlib [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# ├── external: typing [runtime]
# ├── scripts/build_linux_compat.sh
# ├── scripts/run_terminal_bench_harbor.sh
# └── scripts/terminal_bench_records.py
from __future__ import annotations

import argparse
import concurrent.futures
import datetime as dt
import hashlib
import os
from pathlib import Path
import subprocess
import sys
from typing import Any

from terminal_bench_records import (
    adopt_existing_job, append_result, collect_trial_results, completed_recorded_jobs,
    ensure_manifest, summarize_job,
)


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def run(cmd: list[str], *, env: dict[str, str] | None = None, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, check=True, text=True, cwd=cwd, env=env)


def capture(cmd: list[str], *, cwd: Path | None = None) -> str:
    return subprocess.check_output(cmd, text=True, cwd=cwd).strip()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def resolve_existing_file(candidates: list[str | None]) -> Path | None:
    for raw in candidates:
        if not raw:
            continue
        p = Path(raw).expanduser()
        if p.exists() and p.is_file():
            return p.resolve()
    return None


def load_tasks(args: argparse.Namespace) -> list[str]:
    tasks: list[str] = list(args.task)
    if args.tasks_file:
        for line in Path(args.tasks_file).read_text().splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            tasks.append(line)
    deduped: list[str] = []
    seen: set[str] = set()
    for task in tasks:
        if task not in seen:
            seen.add(task)
            deduped.append(task)
    if not deduped:
        raise SystemExit("No tasks provided. Use --task and/or --tasks-file.")
    return deduped


def ensure_binary(root: Path, env: dict[str, str]) -> Path:
    binary_dir = Path(env.get("JCODE_HARBOR_BINARY_DIR", "/tmp/jcode-compat-dist")).expanduser()
    binary_path = Path(env.get("JCODE_HARBOR_BINARY", str(binary_dir / "jcode-linux-x86_64"))).expanduser()
    if not (binary_path.exists() and os.access(binary_path, os.X_OK)):
        run([str(root / "scripts" / "build_linux_compat.sh"), str(binary_dir)], env=env, cwd=root)
    return binary_path.resolve()


def current_settings(root: Path, args: argparse.Namespace) -> dict[str, Any]:
    env = os.environ.copy()
    binary_path = ensure_binary(root, env)
    openai_auth = resolve_existing_file([
        env.get("JCODE_HARBOR_OPENAI_AUTH"),
        "~/.jcode/openai-auth.json",
    ])
    if openai_auth is None:
        raise SystemExit("OpenAI OAuth file not found. Set JCODE_HARBOR_OPENAI_AUTH or log in first.")
    settings: dict[str, Any] = {
        "schema_version": 1,
        "created_at": dt.datetime.now(dt.UTC).isoformat(),
        "repo_root": str(root),
        "git_head": capture(["git", "rev-parse", "HEAD"], cwd=root),
        "runner_script": str((root / "scripts" / "run_terminal_bench_harbor.sh").resolve()),
        "model": args.model,
        "reasoning_effort": os.environ.get("JCODE_OPENAI_REASONING_EFFORT", "high"),
        "service_tier": os.environ.get("JCODE_OPENAI_SERVICE_TIER", "priority"),
        "binary_path": str(binary_path),
        "binary_sha256": sha256_file(binary_path),
        "openai_auth_path": str(openai_auth),
        "dataset": args.dataset,
        "path": str(Path(args.path).resolve()) if args.path else None,
        "attempts_per_task": args.n_attempts,
        "n_concurrent": 1,
        "timeout_multiplier": args.timeout_multiplier,
    }
    return settings


def build_task_command(
    *,
    runner: Path,
    task: str,
    task_jobs_dir: Path,
    job_name: str,
    args: argparse.Namespace,
    pass_through_args: list[str],
) -> list[str]:
    cmd = [
        str(runner),
        "--include-task-name", task,
        "--n-tasks", "1",
        "--n-concurrent", "1",
        "--jobs-dir", str(task_jobs_dir),
        "--job-name", job_name,
        "--yes",
        "--timeout-multiplier", str(args.timeout_multiplier),
        "-k", str(args.n_attempts),
    ]
    if args.path:
        cmd.extend(["--path", str(Path(args.path).resolve())])
    else:
        cmd.extend(["--dataset", args.dataset])
    if args.model:
        cmd.extend(["--model", args.model])
    cmd.extend(pass_through_args)
    return cmd


def execute_task_process(
    *,
    runner: Path,
    task: str,
    task_jobs_dir: Path,
    job_name: str,
    args: argparse.Namespace,
    pass_through_args: list[str],
) -> tuple[str, str, Path, int]:
    cmd = build_task_command(
        runner=runner,
        task=task,
        task_jobs_dir=task_jobs_dir,
        job_name=job_name,
        args=args,
        pass_through_args=pass_through_args,
    )
    print(f"\n=== Running task {task} as {job_name} ===", flush=True)
    env = os.environ.copy()
    env["JCODE_HARBOR_CURRENT_TASK"] = task
    proc = subprocess.run(cmd, text=True, env=env)
    return task, job_name, task_jobs_dir, proc.returncode


def finalize_task_result(
    *,
    campaign_dir: Path,
    task: str,
    job_name: str,
    task_jobs_dir: Path,
    process_return_code: int,
    continue_on_failure: bool,
    required_attempts: int,
) -> tuple[bool, dict[str, Any]]:
    job_result_path = task_jobs_dir / job_name / "result.json"
    trial_results = collect_trial_results(task_jobs_dir / job_name)
    if job_result_path.exists() and trial_results:
        numeric_rewards = [
            trial.get("reward")
            for trial in trial_results
            if isinstance(trial.get("reward"), (int, float))
        ]
        task_result = {
            "task_name": task,
            "job_name": job_name,
            "jobs_dir": str(task_jobs_dir),
            "status": "completed",
            "process_return_code": process_return_code,
            **summarize_job(job_result_path, trial_results),
        }
        if isinstance(task_result.get("mean_reward"), (int, float)) and len(numeric_rewards) >= required_attempts:
            append_result(campaign_dir, task_result)
            print(
                f"Completed {task}: mean_reward={task_result['mean_reward']} trials={len(trial_results)}",
                flush=True,
            )
            return True, task_result

        task_result["status"] = (
            "completed_with_partial_numeric_reward"
            if numeric_rewards
            else "completed_without_numeric_reward"
        )
        append_result(campaign_dir, task_result)
        if continue_on_failure:
            print(
                f"Task {task} produced {len(numeric_rewards)}/{required_attempts} numeric trial rewards; continuing.",
                file=sys.stderr,
            )
            return False, task_result
        return False, task_result

    if process_return_code != 0 or not job_result_path.exists():
        record = {
            "task_name": task,
            "job_name": job_name,
            "status": "failed_to_produce_result",
            "return_code": process_return_code,
            "jobs_dir": str(task_jobs_dir),
        }
        append_result(campaign_dir, record)
        if continue_on_failure:
            print(f"Task {task} failed, continuing because --continue-on-failure is set.", file=sys.stderr)
        return False, record

    if not trial_results:
        record = {
            "task_name": task,
            "job_name": job_name,
            "status": "missing_trial_results",
            "return_code": process_return_code,
            "job_result_path": str(job_result_path),
            "jobs_dir": str(task_jobs_dir),
        }
        append_result(campaign_dir, record)
        if continue_on_failure:
            print(f"Task {task} produced no per-trial results, continuing.", file=sys.stderr)
        return False, record

    raise AssertionError("unreachable")


def prepare_task(campaign_dir: Path, jobs_root: Path, task: str, required_attempts: int) -> tuple[str, Path] | None:
    recorded = completed_recorded_jobs(campaign_dir)
    if task in recorded:
        print(f"\n=== Skipping task {task}; already recorded as {recorded[task]['job_name']} ===", flush=True)
        return None

    task_jobs_dir = jobs_root / task
    task_jobs_dir.mkdir(parents=True, exist_ok=True)

    adopted = adopt_existing_job(campaign_dir, task, task_jobs_dir, required_attempts)
    if adopted is not None:
        print(
            f"\n=== Adopted existing job for {task}: {adopted['job_name']} mean_reward={adopted['mean_reward']} ===",
            flush=True,
        )
        return None

    return task, task_jobs_dir


def main() -> int:
    parser = argparse.ArgumentParser(description="Run a sequential Terminal-Bench campaign for jcode and preserve stitchable artifacts.")
    parser.add_argument("--campaign-dir", required=True, help="Persistent output directory for the campaign")
    parser.add_argument("--task", action="append", default=[], help="Task name to run. Can be passed multiple times.")
    parser.add_argument("--tasks-file", help="File with one task name per line")
    parser.add_argument("--dataset", default="terminal-bench@2.0", help="Harbor dataset name to use")
    parser.add_argument("--path", help="Local task/dataset path to use instead of --dataset")
    parser.add_argument("--model", default="openai/gpt-5.4", help="Harbor model string")
    parser.add_argument("-k", "--n-attempts", type=int, default=1, help="Attempts per task")
    parser.add_argument("--timeout-multiplier", type=float, default=1.0)
    parser.add_argument("--continue-on-failure", action="store_true", help="Continue to the next task if one task fails")
    parser.add_argument("--max-parallel-tasks", type=int, default=1, help="Maximum number of separate task jobs to run at once")
    parser.add_argument("harbor_args", nargs=argparse.REMAINDER, help="Extra args passed through after '--'")
    args = parser.parse_args()

    root = repo_root()
    campaign_dir = Path(args.campaign_dir).expanduser().resolve()
    campaign_dir.mkdir(parents=True, exist_ok=True)
    jobs_root = campaign_dir / "harbor-jobs"
    jobs_root.mkdir(parents=True, exist_ok=True)

    tasks = load_tasks(args)
    settings = current_settings(root, args)
    ensure_manifest(campaign_dir, settings)

    pass_through_args = list(args.harbor_args)
    if pass_through_args and pass_through_args[0] == "--":
        pass_through_args = pass_through_args[1:]

    runner = root / "scripts" / "run_terminal_bench_harbor.sh"

    pending: list[tuple[str, Path, str]] = []
    for task in tasks:
        prepared = prepare_task(campaign_dir, jobs_root, task, args.n_attempts)
        if prepared is None:
            continue
        task_name, task_jobs_dir = prepared
        existing_runs = [p for p in task_jobs_dir.iterdir() if p.is_dir()]
        run_index = len(existing_runs) + 1
        job_name = f"run-{run_index:03d}"
        pending.append((task_name, task_jobs_dir, job_name))

    if not pending:
        return 0

    max_workers = max(1, args.max_parallel_tasks)
    if max_workers == 1:
        for task, task_jobs_dir, job_name in pending:
            _, _, _, return_code = execute_task_process(
                runner=runner,
                task=task,
                task_jobs_dir=task_jobs_dir,
                job_name=job_name,
                args=args,
                pass_through_args=pass_through_args,
            )
            ok, _record = finalize_task_result(
                campaign_dir=campaign_dir,
                task=task,
                job_name=job_name,
                task_jobs_dir=task_jobs_dir,
                process_return_code=return_code,
                continue_on_failure=args.continue_on_failure,
                required_attempts=args.n_attempts,
            )
            if not ok and not args.continue_on_failure:
                return return_code or 1
        return 0

    had_failure = False
    with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as executor:
        future_map = {
            executor.submit(
                execute_task_process,
                runner=runner,
                task=task,
                task_jobs_dir=task_jobs_dir,
                job_name=job_name,
                args=args,
                pass_through_args=pass_through_args,
            ): (task, task_jobs_dir, job_name)
            for task, task_jobs_dir, job_name in pending
        }
        for future in concurrent.futures.as_completed(future_map):
            task, task_jobs_dir, job_name = future_map[future]
            _task, _job_name, _task_jobs_dir, return_code = future.result()
            ok, _record = finalize_task_result(
                campaign_dir=campaign_dir,
                task=task,
                job_name=job_name,
                task_jobs_dir=task_jobs_dir,
                process_return_code=return_code,
                continue_on_failure=args.continue_on_failure,
                required_attempts=args.n_attempts,
            )
            if not ok:
                had_failure = True

    return 1 if had_failure and not args.continue_on_failure else 0


if __name__ == "__main__":
    raise SystemExit(main())
