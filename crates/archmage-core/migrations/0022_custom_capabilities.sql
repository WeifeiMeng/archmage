CREATE TABLE custom_capabilities(
 key TEXT PRIMARY KEY NOT NULL CHECK(key GLOB 'custom-*' AND length(key)=43),
 display_name TEXT NOT NULL CHECK(length(trim(display_name))>0),
 description TEXT NOT NULL DEFAULT '',
 extra_instructions TEXT NOT NULL DEFAULT '',
 agent_instance_id TEXT NOT NULL REFERENCES agent_instances(id),
 revision INTEGER NOT NULL DEFAULT 0 CHECK(revision>=0),
 skills_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(skills_json) AND json_type(skills_json)='array'),
 tools_json TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tools_json) AND json_type(tools_json)='array'),
 icon TEXT NOT NULL DEFAULT 'default',
 workspace_access TEXT NOT NULL DEFAULT 'read_only' CHECK(workspace_access IN ('read_only','workspace_write')),
 updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX custom_capabilities_agent_instance ON custom_capabilities(agent_instance_id);

INSERT INTO schema_migrations(version) VALUES(22);
