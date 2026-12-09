ALTER TABLE chats ADD COLUMN deleted_at TEXT;
INSERT INTO schema_migrations(version) VALUES(23);
