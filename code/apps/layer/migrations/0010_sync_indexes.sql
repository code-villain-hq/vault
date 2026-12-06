-- Deleting a user looks up the rows they wrote, and a workspace's applied
-- transactions are cleared with it; both scanned the whole table, since only
-- sync_log's workspace and model had an index.
CREATE INDEX IF NOT EXISTS sync_log_actor_idx ON sync_log (actor_id);
CREATE INDEX IF NOT EXISTS sync_transactions_workspace_idx ON sync_transactions (workspace_id);
