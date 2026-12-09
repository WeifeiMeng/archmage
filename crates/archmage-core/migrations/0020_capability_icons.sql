ALTER TABLE capability_configurations ADD COLUMN icon TEXT NOT NULL DEFAULT 'default';
INSERT INTO schema_migrations(version) VALUES(20);
