-- Purpose: Track input, output, cache reads, cache creation and total tokens on events.
-- Invariants: Each counter defaults to zero and the total is stored independently.
-- Outbound module/file tree:
-- telemetry-worker/migrations/0006_token_usage.sql
-- └── external: Cloudflare D1 [runtime]
ALTER TABLE events ADD COLUMN input_tokens INTEGER DEFAULT 0;
ALTER TABLE events ADD COLUMN output_tokens INTEGER DEFAULT 0;
ALTER TABLE events ADD COLUMN cache_read_input_tokens INTEGER DEFAULT 0;
ALTER TABLE events ADD COLUMN cache_creation_input_tokens INTEGER DEFAULT 0;
ALTER TABLE events ADD COLUMN total_tokens INTEGER DEFAULT 0;
