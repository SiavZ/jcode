-- Purpose: Index event lookups by time range and installation.
-- Invariants: Both indexes start with event and place created_at and telemetry_id in opposite orders.
-- Outbound module/file tree:
-- telemetry-worker/migrations/0007_dashboard_indexes.sql
-- └── external: Cloudflare D1 [runtime]
-- Composite indexes for telemetry dashboard/read-heavy queries.
-- D1/SQLite can use these to satisfy event + time filters and distinct telemetry_id
-- counts without repeatedly scanning the full events table.

CREATE INDEX IF NOT EXISTS idx_events_event_created_telemetry
    ON events(event, created_at, telemetry_id);

CREATE INDEX IF NOT EXISTS idx_events_event_telemetry_created
    ON events(event, telemetry_id, created_at);
