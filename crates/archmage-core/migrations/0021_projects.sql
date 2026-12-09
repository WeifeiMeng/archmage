CREATE TABLE projects(
 id TEXT PRIMARY KEY,
 name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 80),
 folder TEXT NOT NULL UNIQUE,
 source_identity TEXT NOT NULL UNIQUE,
 workspace_kind TEXT NOT NULL CHECK(workspace_kind IN ('folder','git_worktree'))
);
ALTER TABLE chats ADD COLUMN project_id TEXT REFERENCES projects(id);
INSERT INTO schema_migrations(version) VALUES(21);
