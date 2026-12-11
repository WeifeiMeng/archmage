//! Transactional execution ledger. Scheduling, contract validation and OS ownership live above it.
mod capabilities;
pub(crate) mod chat;
mod consultations;
mod flow;
pub use consultations::{Consultation, ConsultationProcessSnapshot};
pub use flow::FlowDelivery;
pub(crate) mod projects;
mod recovery;
pub(crate) mod routing;
mod teams;
pub(crate) mod transitions;
use crate::{
    agent::{
        AgentInstance, AgentInstanceInput, AgentManagementSnapshot, CapabilityBinding,
        adapter_descriptors,
    },
    error::{Error, Result},
    event::Event,
};
use rusqlite::OptionalExtension;
use rusqlite::{Connection, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, time::Duration};

pub struct Store {
    pub(crate) db: Connection,
}

pub(crate) enum AgentObservation<'a> {
    Located {
        version: &'a str,
        path: &'a Path,
    },
    DiscoveryFailed(&'a str),
    Ready {
        version: &'a str,
        thread_id: &'a str,
    },
    Failed(&'a str),
}

#[derive(Debug, Serialize)]
pub struct StoreHealth {
    pub schema_version: i64,
    pub foreign_keys: bool,
    pub synchronous: i64,
    pub journal_mode: String,
    pub busy_timeout_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Run {
    pub id: String,
    pub state: String,
    pub revision: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct RunDefinitionRecord {
    pub id: String,
    pub goal: String,
    pub state: String,
    pub revision: i64,
    pub outcome: Option<String>,
    pub definition: Value,
    pub created_at: String,
    pub last_event_sequence: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    pub id: String,
    pub run_id: String,
    pub key: String,
    pub state: String,
    pub revision: i64,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attempt {
    pub id: String,
    pub node_id: String,
    pub number: i64,
    pub state: String,
    pub revision: i64,
    pub output: Option<Value>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkspaceRecord {
    pub id: String,
    pub run_id: String,
    pub source_root: String,
    pub path: String,
    pub branch: String,
    pub baseline: String,
    pub common_dir: String,
    pub state: String,
    pub revision: i64,
    pub kind: String,
    pub directory_identity: Option<String>,
}

impl WorkspaceRecord {
    pub(crate) fn branch_name(&self) -> Option<&str> {
        (!self.branch.is_empty()).then_some(self.branch.as_str())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Handoff {
    pub input_key: String,
    pub artifact_id: String,
    pub content_hash: String,
    pub producer_attempt_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeResult {
    pub attempt_id: String,
    pub thread_id: String,
    pub result_artifact_id: String,
    pub changeset_artifact_id: Option<String>,
    pub output: Value,
}
pub enum AttemptOutcome {
    /// Caller must have validated the contract. This is a ledger write, not a validation bypass API.
    Succeeded(Value),
    Failed(String),
    Interrupted,
    Cancelled,
}

fn agent_is_bound(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM capability_bindings WHERE agent_instance_id=?1
            UNION ALL
            SELECT 1 FROM custom_capabilities WHERE agent_instance_id=?1
        )",
        [id],
        |row| row.get(0),
    )?)
}

impl Store {
    pub fn health(&self) -> Result<StoreHealth> {
        Ok(StoreHealth {
            schema_version: self.schema_version()?,
            foreign_keys: self.db.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?,
            synchronous: self.db.query_row("PRAGMA synchronous", [], |r| r.get(0))?,
            journal_mode: self.db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?,
            busy_timeout_ms: self.db.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?,
        })
    }
    pub fn open(path: &Path) -> Result<Self> {
        // Database sidecars inherit permissions from the database; reject a symlink target.
        if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(Error::Preflight("database path cannot be a symlink".into()));
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let _file = opts.open(path)?;
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_millis(5000))?;
        db.execute_batch(
            "PRAGMA foreign_keys=OFF; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let has_schema: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migrations')",
            [], |r| r.get(0))?;
        if !has_schema {
            tx.execute_batch(include_str!("../../migrations/0001_initial.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0002_workspaces.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0003_ownership.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0004_contexts.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0005_checks.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0006_runtime.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0007_control.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0008_agents.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0009_capabilities.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0010_teams.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0011_consultations.sql"))?;
            tx.execute_batch(include_str!(
                "../../migrations/0012_consultation_provenance.sql"
            ))?;
            tx.execute_batch(include_str!(
                "../../migrations/0013_capability_guidance.sql"
            ))?;
            tx.execute_batch(include_str!("../../migrations/0014_flow_deliveries.sql"))?;
            tx.execute_batch(include_str!(
                "../../migrations/0015_flow_terminal_states.sql"
            ))?;
            tx.execute_batch(include_str!("../../migrations/0016_deepseek_harness.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0017_qoder.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0018_blocked_flow.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0019_chats.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0020_capability_icons.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0021_projects.sql"))?;
            tx.execute_batch(include_str!(
                "../../migrations/0022_custom_capabilities.sql"
            ))?;
            tx.execute_batch(include_str!("../../migrations/0023_deleted_chats.sql"))?;
            tx.execute_batch(include_str!("../../migrations/0024_agent_credentials.sql"))?;
        } else {
            let mut version: i64 = tx.query_row(
                "SELECT COALESCE(MAX(version),0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )?;
            if version == 1 {
                tx.execute_batch(include_str!("../../migrations/0002_workspaces.sql"))?;
                version = 2;
            }
            if version == 2 {
                tx.execute_batch(include_str!("../../migrations/0003_ownership.sql"))?;
                version = 3;
            }
            if version == 3 {
                tx.execute_batch(include_str!("../../migrations/0004_contexts.sql"))?;
                version = 4;
            }
            if version == 4 {
                tx.execute_batch(include_str!("../../migrations/0005_checks.sql"))?;
                version = 5;
            }
            if version == 5 {
                tx.execute_batch(include_str!("../../migrations/0006_runtime.sql"))?;
                version = 6;
            }
            if version == 6 {
                tx.execute_batch(include_str!("../../migrations/0007_control.sql"))?;
                version = 7;
            }
            if version == 7 {
                tx.execute_batch(include_str!("../../migrations/0008_agents.sql"))?;
                version = 8;
            }
            if version == 8 {
                tx.execute_batch(include_str!("../../migrations/0009_capabilities.sql"))?;
                version = 9;
            }
            if version == 9 {
                tx.execute_batch(include_str!("../../migrations/0010_teams.sql"))?;
                version = 10;
            }
            if version == 10 {
                tx.execute_batch(include_str!("../../migrations/0011_consultations.sql"))?;
                version = 11;
            }
            if version == 11 {
                tx.execute_batch(include_str!(
                    "../../migrations/0012_consultation_provenance.sql"
                ))?;
                version = 12;
            }
            if version == 12 {
                tx.execute_batch(include_str!(
                    "../../migrations/0013_capability_guidance.sql"
                ))?;
                version = 13;
            }
            if version == 13 {
                tx.execute_batch(include_str!("../../migrations/0014_flow_deliveries.sql"))?;
                version = 14;
            }
            if version == 14 {
                tx.execute_batch(include_str!(
                    "../../migrations/0015_flow_terminal_states.sql"
                ))?;
                version = 15;
            }
            if version == 15 {
                tx.execute_batch(include_str!("../../migrations/0016_deepseek_harness.sql"))?;
                version = 16;
            }
            if version == 16 {
                tx.execute_batch(include_str!("../../migrations/0017_qoder.sql"))?;
                version = 17;
            }
            if version == 17 {
                tx.execute_batch(include_str!("../../migrations/0018_blocked_flow.sql"))?;
                version = 18;
            }
            if version == 18 {
                tx.execute_batch(include_str!("../../migrations/0019_chats.sql"))?;
                version = 19;
            }
            if version == 19 {
                tx.execute_batch(include_str!("../../migrations/0020_capability_icons.sql"))?;
                version = 20;
            }
            if version == 20 {
                tx.execute_batch(include_str!("../../migrations/0021_projects.sql"))?;
                version = 21;
            }
            if version == 21 {
                tx.execute_batch(include_str!(
                    "../../migrations/0022_custom_capabilities.sql"
                ))?;
                version = 22;
            }
            if version == 22 {
                tx.execute_batch(include_str!("../../migrations/0023_deleted_chats.sql"))?;
                version = 23;
            }
            if version == 23 {
                tx.execute_batch(include_str!("../../migrations/0024_agent_credentials.sql"))?;
                version = 24;
            }
            if version != 24 {
                return Err(Error::Preflight(format!(
                    "unsupported database schema {version}"
                )));
            }
        }
        let violations: i64 =
            tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if violations != 0 {
            return Err(Error::Preflight(format!(
                "database has {violations} foreign key violations after migration"
            )));
        }
        tx.commit()?;
        db.execute_batch("PRAGMA foreign_keys=ON")?;
        Ok(Self { db })
    }
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })?)
    }
    pub fn run(&self, id: &str) -> Result<Run> {
        Ok(self.db.query_row(
            "SELECT id,state,revision FROM runs WHERE id=?1",
            [id],
            |r| {
                Ok(Run {
                    id: r.get(0)?,
                    state: r.get(1)?,
                    revision: r.get(2)?,
                })
            },
        )?)
    }

    pub(crate) fn run_definition(&self, id: &str) -> Result<RunDefinitionRecord> {
        Ok(self.db.query_row(
            "SELECT r.id,r.goal,r.state,r.revision,r.outcome,r.definition_json,r.created_at,
                    COALESCE(MAX(e.event_seq),0)
             FROM runs r LEFT JOIN events e ON e.run_id=r.id
             WHERE r.id=?1 GROUP BY r.id",
            [id],
            run_definition_row,
        )?)
    }

    pub(crate) fn run_definitions(&self) -> Result<Vec<RunDefinitionRecord>> {
        let mut query = self.db.prepare(
            "SELECT r.id,r.goal,r.state,r.revision,r.outcome,r.definition_json,r.created_at,
                    COALESCE(MAX(e.event_seq),0)
             FROM runs r LEFT JOIN events e ON e.run_id=r.id
             WHERE NOT EXISTS(SELECT 1 FROM chat_turns t JOIN chats c ON c.id=t.chat_id
                              WHERE t.run_id=r.id AND c.deleted_at IS NOT NULL)
             GROUP BY r.id ORDER BY r.created_at DESC, r.id DESC",
        )?;
        Ok(query
            .query_map([], run_definition_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn node(&self, id: &str) -> Result<Node> {
        Ok(self.db.query_row(
            "SELECT id,run_id,node_key,state,revision FROM node_runs WHERE id=?1",
            [id],
            node_row,
        )?)
    }
    pub fn nodes(&self, run: &str) -> Result<Vec<Node>> {
        let mut q=self.db.prepare("SELECT id,run_id,node_key,state,revision FROM node_runs WHERE run_id=?1 ORDER BY ordinal")?;
        Ok(q.query_map([run], node_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn attempt(&self, id: &str) -> Result<Attempt> {
        Ok(self.db.query_row("SELECT id,node_run_id,attempt_number,state,revision,output_json FROM attempts WHERE id=?1", [id], attempt_row)?)
    }
    pub fn workspace_for_run(&self, run: &str) -> Result<WorkspaceRecord> {
        if let Some(chat) = self.chat_for_run(run)? {
            if chat.workspace_kind == "folder" {
                return chat.folder_workspace();
            }
            let mut record = self.owned_workspace(&chat.workspace_run_id)?;
            record.directory_identity = chat.workspace_identity;
            return Ok(record);
        }
        self.owned_workspace(run)
    }

    pub(crate) fn owned_workspace(&self, run: &str) -> Result<WorkspaceRecord> {
        Ok(self.db.query_row(
            "SELECT id,run_id,source_root,path,branch,baseline,common_dir,state,revision FROM workspaces WHERE run_id=?1",
            [run],
            workspace_row,
        )?)
    }
    pub fn events(&self, run: &str, after: i64) -> Result<Vec<Event>> {
        let mut q=self.db.prepare("SELECT run_id,event_seq,event_type,node_id,attempt_id,schema_version,payload_json,created_at FROM events WHERE run_id=?1 AND event_seq>?2 ORDER BY event_seq")?;
        Ok(q.query_map(rusqlite::params![run, after], |r| {
            Ok(Event {
                run_id: r.get(0)?,
                sequence: r.get(1)?,
                event_type: r.get(2)?,
                node_id: r.get(3)?,
                attempt_id: r.get(4)?,
                schema_version: r.get(5)?,
                payload: parse_json(r.get::<_, String>(6)?, 6)?,
                created_at: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn attempt_context(&self, attempt: &str) -> Result<String> {
        Ok(self.db.query_row(
            "SELECT context_id FROM attempts WHERE id=?1",
            [attempt],
            |r| r.get(0),
        )?)
    }
    pub fn handoffs_for_context(&self, context: &str) -> Result<Vec<Handoff>> {
        let mut q = self.db.prepare("SELECT input_key,artifact_id,content_hash,producer_attempt_id FROM handoffs WHERE context_id=?1 ORDER BY input_key")?;
        Ok(q.query_map([context], |r| {
            Ok(Handoff {
                input_key: r.get(0)?,
                artifact_id: r.get(1)?,
                content_hash: r.get(2)?,
                producer_attempt_id: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn node_result(&self, run: &str, node_key: &str) -> Result<NodeResult> {
        Ok(self.db.query_row(
            "SELECT a.id,a.thread_id,a.result_artifact_id,a.changeset_artifact_id,a.output_json
             FROM attempts a JOIN node_runs n ON n.id=a.node_run_id
             WHERE n.run_id=?1 AND n.node_key=?2 AND a.state='succeeded'
             ORDER BY a.attempt_number DESC LIMIT 1",
            rusqlite::params![run, node_key],
            |row| {
                Ok(NodeResult {
                    attempt_id: row.get(0)?,
                    thread_id: row.get(1)?,
                    result_artifact_id: row.get(2)?,
                    changeset_artifact_id: row.get(3)?,
                    output: parse_json(row.get(4)?, 4)?,
                })
            },
        )?)
    }

    pub fn optional_node_result(&self, run: &str, node_key: &str) -> Result<Option<NodeResult>> {
        Ok(self
            .db
            .query_row(
                "SELECT a.id,a.thread_id,a.result_artifact_id,a.changeset_artifact_id,a.output_json
                 FROM attempts a JOIN node_runs n ON n.id=a.node_run_id
                 WHERE n.run_id=?1 AND n.node_key=?2 AND a.state='succeeded'
                 ORDER BY a.attempt_number DESC LIMIT 1",
                rusqlite::params![run, node_key],
                |row| {
                    Ok(NodeResult {
                        attempt_id: row.get(0)?,
                        thread_id: row.get(1)?,
                        result_artifact_id: row.get(2)?,
                        changeset_artifact_id: row.get(3)?,
                        output: parse_json(row.get(4)?, 4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn agent_management_snapshot(&self) -> Result<AgentManagementSnapshot> {
        Ok(AgentManagementSnapshot {
            adapters: adapter_descriptors(),
            instances: self.agent_instances()?,
            bindings: self.capability_bindings()?,
        })
    }

    pub(crate) fn insert_discovered_agent(
        &self,
        input: &AgentInstanceInput,
        version: &str,
        source: &str,
    ) -> Result<bool> {
        input.validate()?;
        let path = input.executable_path.as_deref().map(Path::to_string_lossy);
        let changed = self.db.execute(
            "INSERT INTO agent_instances(
                id,provider_kind,display_name,executable_path,provider_route,model,
                provider_config_json,enabled,discovered_version,detected_path,installation_source
             ) VALUES(?1,?2,?3,?4,?5,?6,'{}',1,?7,?4,?8)
             ON CONFLICT(id) DO NOTHING",
            rusqlite::params![
                input.id,
                input.provider_kind.as_str(),
                input.display_name,
                path,
                input.provider_route,
                input.model,
                version,
                source,
            ],
        )?;
        Ok(changed == 1)
    }

    pub(crate) fn agent_verification_is_fresh(&self, id: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT COALESCE(
                connection_state='ready' AND
                unixepoch('now') - unixepoch(last_verified_at) BETWEEN 0 AND 86399, 0)
             FROM agent_instances WHERE id=?1",
            [id],
            |row| row.get(0),
        )?)
    }

    pub fn agent_instances(&self) -> Result<Vec<AgentInstance>> {
        let mut query = self.db.prepare(
            "SELECT id,provider_kind,display_name,executable_path,provider_route,model,agent_name,
                    provider_config_json,enabled,
                    connection_state,discovered_version,last_verified_at,last_error,
                    verification_thread_id,credential_ref,detected_path,installation_source
             FROM agent_instances ORDER BY created_at,id",
        )?;
        Ok(query
            .query_map([], agent_instance_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn agent_instance(&self, id: &str) -> Result<AgentInstance> {
        Ok(self.db.query_row(
            "SELECT id,provider_kind,display_name,executable_path,provider_route,model,agent_name,
                    provider_config_json,enabled,
                    connection_state,discovered_version,last_verified_at,last_error,
                    verification_thread_id,credential_ref,detected_path,installation_source
             FROM agent_instances WHERE id=?1",
            [id],
            agent_instance_row,
        )?)
    }

    pub fn save_agent_instance(&mut self, input: &AgentInstanceInput) -> Result<()> {
        input.validate()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !input.enabled && agent_is_bound(&tx, &input.id)? {
            return Err(Error::Preflight(
                "a bound agent instance cannot be disabled".into(),
            ));
        }
        let executable_path = input
            .executable_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let provider_config_json = serde_json::to_string(&input.provider_config)
            .map_err(|error| Error::Preflight(error.to_string()))?;
        tx.execute(
            "INSERT INTO agent_instances(
                id,provider_kind,display_name,executable_path,provider_route,model,agent_name,
                provider_config_json,enabled
             ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
             ON CONFLICT(id) DO UPDATE SET
                display_name=excluded.display_name,
                executable_path=excluded.executable_path,
                provider_route=excluded.provider_route,
                model=excluded.model,
                agent_name=excluded.agent_name,
                provider_config_json=excluded.provider_config_json,
                enabled=excluded.enabled,
                detected_path=CASE WHEN agent_instances.executable_path IS excluded.executable_path
                    THEN agent_instances.detected_path ELSE NULL END,
                installation_source=CASE WHEN agent_instances.executable_path IS excluded.executable_path
                    THEN agent_instances.installation_source ELSE NULL END,
                connection_state=CASE
                    WHEN agent_instances.executable_path IS excluded.executable_path
                     AND agent_instances.provider_route IS excluded.provider_route
                     AND agent_instances.model IS excluded.model
                     AND agent_instances.agent_name IS excluded.agent_name
                     AND agent_instances.provider_config_json IS excluded.provider_config_json
                    THEN agent_instances.connection_state ELSE 'unverified' END,
                discovered_version=CASE
                    WHEN agent_instances.executable_path IS excluded.executable_path
                     AND agent_instances.provider_route IS excluded.provider_route
                     AND agent_instances.model IS excluded.model
                     AND agent_instances.agent_name IS excluded.agent_name
                     AND agent_instances.provider_config_json IS excluded.provider_config_json
                    THEN agent_instances.discovered_version ELSE NULL END,
                last_verified_at=CASE
                    WHEN agent_instances.executable_path IS excluded.executable_path
                     AND agent_instances.provider_route IS excluded.provider_route
                     AND agent_instances.model IS excluded.model
                     AND agent_instances.agent_name IS excluded.agent_name
                     AND agent_instances.provider_config_json IS excluded.provider_config_json
                    THEN agent_instances.last_verified_at ELSE NULL END,
                last_error=CASE
                    WHEN agent_instances.executable_path IS excluded.executable_path
                     AND agent_instances.provider_route IS excluded.provider_route
                     AND agent_instances.model IS excluded.model
                     AND agent_instances.agent_name IS excluded.agent_name
                     AND agent_instances.provider_config_json IS excluded.provider_config_json
                    THEN agent_instances.last_error ELSE NULL END,
                verification_thread_id=CASE
                    WHEN agent_instances.executable_path IS excluded.executable_path
                     AND agent_instances.provider_route IS excluded.provider_route
                     AND agent_instances.model IS excluded.model
                     AND agent_instances.agent_name IS excluded.agent_name
                     AND agent_instances.provider_config_json IS excluded.provider_config_json
                    THEN agent_instances.verification_thread_id ELSE NULL END,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
            rusqlite::params![
                input.id,
                input.provider_kind.as_str(),
                input.display_name.trim(),
                executable_path,
                input.provider_route.as_ref().map(|value| value.trim()),
                input.model.as_ref().map(|value| value.trim()),
                input.agent_name.as_ref().map(|value| value.trim()),
                provider_config_json,
                input.enabled,
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn delete_agent_instance(&mut self, id: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if agent_is_bound(&tx, id)? {
            return Err(Error::Preflight(
                "a bound agent instance cannot be deleted".into(),
            ));
        }
        let changed = tx.execute("DELETE FROM agent_instances WHERE id=?1", [id])?;
        if changed == 1 {
            tx.commit()?;
            Ok(())
        } else {
            Err(Error::Preflight(format!("unknown agent instance: {id}")))
        }
    }

    pub fn capability_bindings(&self) -> Result<Vec<CapabilityBinding>> {
        let mut query = self.db.prepare(
            "SELECT capability,agent_instance_id FROM (
                SELECT capability,agent_instance_id FROM capability_bindings
                UNION ALL
                SELECT key AS capability,agent_instance_id FROM custom_capabilities
             )
             ORDER BY CASE capability WHEN 'designer' THEN 0 WHEN 'coder' THEN 1
                                      WHEN 'tester' THEN 2 WHEN 'reviewer' THEN 3 ELSE 4 END,capability",
        )?;
        Ok(query
            .query_map([], |row| {
                Ok(CapabilityBinding {
                    capability: row.get(0)?,
                    agent_instance_id: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn bind_capability(&mut self, capability: &str, agent_instance_id: &str) -> Result<()> {
        if !crate::agent::BUILTIN_CAPABILITIES.contains(&capability) {
            return Err(Error::Preflight(format!(
                "unknown capability: {capability}"
            )));
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        capabilities::require_capability_agent(&tx, agent_instance_id)?;
        tx.execute(
            "INSERT INTO capability_bindings(capability,agent_instance_id,updated_at)
             VALUES(?1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))
             ON CONFLICT(capability) DO UPDATE SET
                agent_instance_id=excluded.agent_instance_id,
                updated_at=excluded.updated_at",
            rusqlite::params![capability, agent_instance_id],
        )?;
        tx.execute(
            "UPDATE capability_configurations SET revision=revision+1,
                    updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE key=?1",
            [capability],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn record_agent_ready(&mut self, id: &str, version: &str, thread_id: &str) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE agent_instances SET
                connection_state='ready', discovered_version=?2,
                last_verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                last_error=NULL, verification_thread_id=?3,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id=?1",
            rusqlite::params![id, version, thread_id],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(Error::Preflight(format!("unknown agent instance: {id}")))
        }
    }

    pub fn record_agent_discovered(&mut self, id: &str, version: &str) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE agent_instances SET
                connection_state=CASE WHEN discovered_version=?2 AND connection_state='ready' THEN 'ready' ELSE 'unverified' END,
                last_verified_at=CASE WHEN discovered_version=?2 AND connection_state='ready' THEN last_verified_at ELSE NULL END,
                verification_thread_id=CASE WHEN discovered_version=?2 AND connection_state='ready' THEN verification_thread_id ELSE NULL END,
                discovered_version=?2, last_error=NULL,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
            rusqlite::params![id, version],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(Error::Preflight(format!("unknown agent instance: {id}")))
        }
    }

    pub fn record_agent_discovery_failed(&mut self, id: &str) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE agent_instances SET connection_state='failed', discovered_version=NULL,
                last_verified_at=NULL, last_error='Codex executable inspection failed',
                verification_thread_id=NULL,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
            [id],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(Error::Preflight(format!("unknown agent instance: {id}")))
        }
    }

    pub(crate) fn record_agent_observation_if_current(
        &mut self,
        expected: &AgentInstance,
        observation: AgentObservation<'_>,
    ) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        type AgentExecutionIdentity = (
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            String,
            bool,
            Option<String>,
            Option<String>,
        );
        let current: Option<AgentExecutionIdentity> = tx
            .query_row(
                "SELECT provider_kind,executable_path,provider_route,model,agent_name,
                        provider_config_json,enabled,credential_ref,detected_path FROM agent_instances WHERE id=?1",
                [&expected.id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                        row.get(7)?,
                        row.get(8)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            provider,
            path,
            provider_route,
            model,
            agent_name,
            provider_config,
            enabled,
            credential_ref,
            detected_path,
        )) = current
        else {
            return Ok(false);
        };
        let expected_path = expected
            .executable_path
            .as_ref()
            .map(|value| value.to_string_lossy().into_owned());
        if provider != expected.provider_kind.as_str()
            || path != expected_path
            || provider_route != expected.provider_route
            || model != expected.model
            || agent_name != expected.agent_name
            || parse_json(provider_config, 5)? != expected.provider_config
            || enabled != expected.enabled
            || credential_ref != expected.credential_ref
            || detected_path.as_deref()
                != expected
                    .detected_path
                    .as_deref()
                    .map(Path::to_string_lossy)
                    .as_deref()
        {
            return Ok(false);
        }
        match observation {
            AgentObservation::Located { version, path } => {
                tx.execute(
                    "UPDATE agent_instances SET
                        connection_state=CASE WHEN detected_path=?3 AND discovered_version=?2 AND connection_state='ready' THEN 'ready' ELSE 'unverified' END,
                        last_verified_at=CASE WHEN detected_path=?3 AND discovered_version=?2 AND connection_state='ready' THEN last_verified_at ELSE NULL END,
                        verification_thread_id=CASE WHEN detected_path=?3 AND discovered_version=?2 AND connection_state='ready' THEN verification_thread_id ELSE NULL END,
                        installation_source=CASE WHEN detected_path=?3 THEN COALESCE(installation_source,'local') ELSE 'local' END,
                        detected_path=?3, discovered_version=?2, last_error=NULL,
                        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                    rusqlite::params![expected.id, version, path.to_string_lossy()],
                )?;
            }
            AgentObservation::DiscoveryFailed(message) => {
                tx.execute(
                    "UPDATE agent_instances SET connection_state='failed', discovered_version=NULL, detected_path=NULL,
                        last_verified_at=NULL, last_error=?2,
                        verification_thread_id=NULL,
                        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                    rusqlite::params![expected.id, message],
                )?;
            }
            AgentObservation::Ready { version, thread_id } => {
                tx.execute(
                    "UPDATE agent_instances SET connection_state='ready', discovered_version=?2,
                        last_verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                        last_error=NULL, verification_thread_id=?3,
                        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                    rusqlite::params![expected.id, version, thread_id],
                )?;
            }
            AgentObservation::Failed(message) => {
                tx.execute(
                    "UPDATE agent_instances SET connection_state='failed',
                        last_verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                        last_error=?2, verification_thread_id=NULL,
                        updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                    rusqlite::params![expected.id, message],
                )?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn update_agent_credential(
        &self,
        expected: &AgentInstance,
        reference: &str,
    ) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE agent_instances SET credential_ref=?4,
                connection_state='unverified', last_verified_at=NULL, last_error=NULL,
                verification_thread_id=NULL,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id=?1 AND provider_kind=?2 AND credential_ref IS ?3 AND enabled=1",
            rusqlite::params![
                expected.id,
                expected.provider_kind.as_str(),
                expected.credential_ref,
                reference
            ],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(Error::Conflict)
        }
    }

    pub fn record_agent_failed(&mut self, id: &str, message: &str) -> Result<()> {
        let changed = self.db.execute(
            "UPDATE agent_instances SET
                connection_state='failed', last_verified_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                last_error=?2, verification_thread_id=NULL,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE id=?1",
            rusqlite::params![id, message],
        )?;
        if changed == 1 {
            Ok(())
        } else {
            Err(Error::Preflight(format!("unknown agent instance: {id}")))
        }
    }
}

fn agent_instance_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AgentInstance> {
    let provider: String = row.get(1)?;
    let connection: String = row.get(9)?;
    let provider_kind = provider.parse().map_err(|error: Error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let connection_state = connection.parse().map_err(|error: Error| {
        rusqlite::Error::FromSqlConversionFailure(9, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let executable_path: Option<String> = row.get(3)?;
    let credential_ref: Option<String> = row.get(14)?;
    Ok(AgentInstance {
        id: row.get(0)?,
        provider_kind,
        display_name: row.get(2)?,
        executable_path: executable_path.map(Into::into),
        provider_route: row.get(4)?,
        model: row.get(5)?,
        agent_name: row.get(6)?,
        provider_config: parse_json(row.get(7)?, 7)?,
        enabled: row.get(8)?,
        connection_state,
        discovered_version: row.get(10)?,
        detected_path: row.get::<_, Option<String>>(15)?.map(Into::into),
        installation_source: row.get(16)?,
        last_verified_at: row.get(11)?,
        last_error: row.get(12)?,
        verification_thread_id: row.get(13)?,
        has_saved_credential: credential_ref
            .as_deref()
            .is_some_and(|reference| !reference.starts_with("native:")),
        credential_ref,
    })
}
fn workspace_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRecord> {
    Ok(WorkspaceRecord {
        id: r.get(0)?,
        run_id: r.get(1)?,
        source_root: r.get(2)?,
        path: r.get(3)?,
        branch: r.get(4)?,
        baseline: r.get(5)?,
        common_dir: r.get(6)?,
        state: r.get(7)?,
        revision: r.get(8)?,
        kind: "git_worktree".into(),
        directory_identity: None,
    })
}
fn parse_json(text: String, column: usize) -> rusqlite::Result<Value> {
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, Box::new(e))
    })
}
fn node_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Node> {
    Ok(Node {
        id: r.get(0)?,
        run_id: r.get(1)?,
        key: r.get(2)?,
        state: r.get(3)?,
        revision: r.get(4)?,
    })
}
fn attempt_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Attempt> {
    let output: Option<String> = r.get(5)?;
    Ok(Attempt {
        id: r.get(0)?,
        node_id: r.get(1)?,
        number: r.get(2)?,
        state: r.get(3)?,
        revision: r.get(4)?,
        output: output.map(|s| parse_json(s, 5)).transpose()?,
    })
}

fn run_definition_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RunDefinitionRecord> {
    Ok(RunDefinitionRecord {
        id: r.get(0)?,
        goal: r.get(1)?,
        state: r.get(2)?,
        revision: r.get(3)?,
        outcome: r.get(4)?,
        definition: parse_json(r.get(5)?, 5)?,
        created_at: r.get(6)?,
        last_event_sequence: r.get(7)?,
    })
}
