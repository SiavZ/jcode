# Purpose: Load the release gate script and provide fake CI runs, jobs and API replies.
# Invariants: The repository root is found from this file, so moving it changes ROOT.
# Outbound module/file tree:
# tests/release_ci/fixtures.py
# ├── external: copy [test]
# ├── external: importlib [test]
# ├── external: pathlib [test]
# └── scripts/check_release_ci.py
"""Release gate module under test and the fake GitHub API its tests use."""

import copy
import importlib.util
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("release_ci", ROOT / "scripts/check_release_ci.py")
gate = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gate)
SHA = "a" * 40
REPO = "owner/repo"


def run(**changes):
    result = dict(id=100, run_number=10, run_attempt=1, head_sha=SHA,
                  event="push", head_branch="master", path=".github/workflows/ci.yml",
                  status="completed", conclusion="success")
    result.update(changes)
    return result


def jobs(attempt=1):
    return [dict(name=name, status="completed", conclusion="success", run_attempt=attempt)
            for name in gate.MANDATORY_JOBS]


def historical_jobs():
    return [dict(name="Quality Guardrails", status="completed", conclusion="success"), *jobs()]


class FakeAPI:
    def __init__(self, runs=None, detail=None, job_list=None, confirmation=None):
        self.runs = [run()] if runs is None else runs
        self.detail = run() if detail is None else detail
        self.jobs = jobs() if job_list is None else job_list
        self.confirmation = confirmation
        self.calls = []
        self.details = 0

    def __call__(self, endpoint, paginated=False):
        self.calls.append((endpoint, paginated))
        if "/workflows/ci.yml/runs?" in endpoint:
            page = {"workflow_runs": copy.deepcopy(self.runs)}
            return [page] if paginated else page
        if "/jobs?" in endpoint:
            return [{"jobs": copy.deepcopy(self.jobs)}]
        self.details += 1
        return copy.deepcopy(self.confirmation if self.details > 1 and self.confirmation else self.detail)
