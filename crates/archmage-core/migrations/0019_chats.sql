CREATE TABLE chats(
 id TEXT PRIMARY KEY,
 title TEXT NOT NULL,
 folder TEXT NOT NULL,
 workspace_kind TEXT NOT NULL CHECK(workspace_kind IN ('folder','git_worktree')),
 workspace_path TEXT NOT NULL,
 workspace_run_id TEXT NOT NULL UNIQUE REFERENCES runs(id),
 source_identity TEXT NOT NULL,
 workspace_identity TEXT,
 branch TEXT,
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE chat_turns(
 run_id TEXT PRIMARY KEY REFERENCES runs(id),
 chat_id TEXT NOT NULL REFERENCES chats(id),
 ordinal INTEGER NOT NULL CHECK(ordinal>=1),
 request_id TEXT NOT NULL UNIQUE,
 request_hash TEXT NOT NULL,
 team_id TEXT NOT NULL,
 team_name TEXT NOT NULL,
 parent_run_id TEXT REFERENCES chat_turns(run_id),
 start_snapshot_id TEXT,
 end_snapshot_id TEXT,
 continuation_json TEXT CHECK(continuation_json IS NULL OR json_valid(continuation_json)),
 released_at TEXT,
 UNIQUE(chat_id,ordinal)
);
CREATE INDEX active_chat_turns ON chat_turns(chat_id) WHERE released_at IS NULL;
INSERT INTO schema_migrations(version) VALUES(19);
