-- Purpose: Store optional written feedback alongside event ratings.
-- Invariants: Adding nullable feedback_text leaves earlier events without a comment.
-- Outbound module/file tree:
-- telemetry-worker/migrations/0009_feedback_text.sql
-- └── external: Cloudflare D1 [runtime]
ALTER TABLE events ADD COLUMN feedback_text TEXT;
