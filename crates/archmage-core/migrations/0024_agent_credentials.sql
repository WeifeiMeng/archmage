ALTER TABLE agent_instances ADD COLUMN credential_ref TEXT;
ALTER TABLE agent_instances ADD COLUMN detected_path TEXT;
ALTER TABLE agent_instances ADD COLUMN installation_source TEXT CHECK (installation_source IN ('local','archmage'));
INSERT INTO schema_migrations(version) VALUES(24);
