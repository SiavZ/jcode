-- Purpose: Separate benchmark requests from organic discovery traffic.
-- Invariants: The indexed benchmark_run flag is non-null and defaults to zero on existing rows.
-- Outbound module/file tree:
-- telemetry-worker/migrations/0019_discovery_benchmark_runs.sql
-- └── external: Cloudflare D1 [runtime]
-- Keep live Discovery benchmarks out of ordinary sponsored-discovery analysis.
ALTER TABLE discovery_details
    ADD COLUMN benchmark_run INTEGER NOT NULL DEFAULT 0;

CREATE INDEX IF NOT EXISTS idx_discovery_benchmark_run
    ON discovery_details(benchmark_run);
