-- Migration 0168: structured failure detail payload on download_queue
-- Additive nullable JSON column; legacy rows keep failure_detail = NULL.

ALTER TABLE download_queue ADD COLUMN failure_detail TEXT;
