use super::{
    Store, WorkspaceRecord, parse_json,
    transitions::{event, insert_run_definition},
};
use crate::{
    error::{Error, Result},
    process::ProcessIdentity,
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Debug, Clone)]
pub(crate) struct ChatRecord {
    pub id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub folder: String,
    pub workspace_kind: String,
    pub workspace_path: String,
    pub workspace_run_id: String,
    pub source_identity: String,
    pub workspace_identity: Option<String>,
    pub branch: Option<String>,
}

impl ChatRecord {
    pub fn folder_workspace(&self) -> Result<WorkspaceRecord> {
        let identity = self
            .workspace_identity
            .clone()
            .ok_or_else(|| Error::Workspace("the folder has not been prepared".into()))?;
        Ok(WorkspaceRecord {
            id: self.id.clone(),
            run_id: self.workspace_run_id.clone(),
            source_root: self.folder.clone(),
            path: self.workspace_path.clone(),
            branch: String::new(),
            baseline: String::new(),
            common_dir: String::new(),
            state: "ready".into(),
            revision: 0,
            kind: self.workspace_kind.clone(),
            directory_identity: Some(identity),
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSummary {
    pub id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub folder: String,
    pub workspace: Option<String>,
    pub workspace_kind: String,
    pub branch: Option<String>,
    pub turns: Vec<ChatTurn>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurn {
    pub request_id: String,
    pub run_id: String,
    pub parent_run_id: Option<String>,
    pub goal: String,
    pub team_id: String,
    pub team_name: String,
    pub state: String,
    pub outcome: Option<String>,
    pub created_at: String,
    pub ready_for_continuation: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAttemptResult {
    pub node_id: String,
    pub attempt_id: String,
    pub thread_id: String,
    pub result_artifact_id: String,
    pub changeset_artifact_id: Option<String>,
    pub output: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_changes: Option<Vec<ChatFileChange>>,
    #[serde(skip)]
    pub capability: String,
}

#[derive(Debug, serde::Deserialize, Serialize)]
pub struct ChatFileChange {
    pub path: String,
    pub change: String,
}

pub(crate) struct ChatHead {
    pub run_id: String,
    pub state: String,
    pub end_snapshot_id: Option<String>,
    pub released: bool,
}

pub(crate) struct ChatAdmission<'a> {
    pub chat: &'a ChatRecord,
    pub parent_run_id: Option<&'a str>,
    pub run_id: &'a str,
    pub request_id: &'a str,
    pub request_hash: &'a str,
    pub goal: &'a str,
    pub team_id: &'a str,
    pub team_name: &'a str,
    pub nodes: &'a [&'a str],
    pub definition: &'a Value,
    pub start_snapshot_id: Option<&'a str>,
    pub continuation: Option<&'a Value>,
}

const CHAT_COLUMNS: &str = "c.id,c.title,c.folder,c.workspace_kind,c.workspace_path,c.workspace_run_id,c.source_identity,c.workspace_identity,c.branch,c.project_id";

fn chat_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChatRecord> {
    Ok(ChatRecord {
        id: row.get(0)?,
        title: row.get(1)?,
        folder: row.get(2)?,
        workspace_kind: row.get(3)?,
        workspace_path: row.get(4)?,
        workspace_run_id: row.get(5)?,
        source_identity: row.get(6)?,
        workspace_identity: row.get(7)?,
        branch: row.get(8)?,
        project_id: row.get(9)?,
    })
}

impl Store {
    pub(crate) fn chat(&self, id: &str) -> Result<ChatRecord> {
        Ok(self.db.query_row(
            &format!("SELECT {CHAT_COLUMNS} FROM chats c WHERE c.id=?1 AND c.deleted_at IS NULL"),
            [id],
            chat_row,
        )?)
    }

    pub(crate) fn chat_for_run(&self, run: &str) -> Result<Option<ChatRecord>> {
        Ok(self.db.query_row(
            &format!("SELECT {CHAT_COLUMNS} FROM chats c JOIN chat_turns t ON t.chat_id=c.id WHERE t.run_id=?1"),
            [run],
            chat_row,
        ).optional()?)
    }

    pub(crate) fn chat_head(&self, chat: &str) -> Result<ChatHead> {
        Ok(self.db.query_row(
            "SELECT r.id,r.state,t.end_snapshot_id,t.released_at IS NOT NULL
             FROM chat_turns t JOIN runs r ON t.run_id=r.id
             WHERE t.chat_id=?1 ORDER BY t.ordinal DESC LIMIT 1",
            [chat],
            |row| {
                Ok(ChatHead {
                    run_id: row.get(0)?,
                    state: row.get(1)?,
                    end_snapshot_id: row.get(2)?,
                    released: row.get(3)?,
                })
            },
        )?)
    }

    pub(crate) fn chat_request(
        &self,
        request: &str,
        hash: &str,
    ) -> Result<Option<(String, String)>> {
        let existing = self
            .db
            .query_row(
                "SELECT t.chat_id,t.run_id,t.request_hash,c.deleted_at IS NOT NULL
                 FROM chat_turns t JOIN chats c ON c.id=t.chat_id WHERE t.request_id=?1",
                [request],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, bool>(3)?,
                    ))
                },
            )
            .optional()?;
        match existing {
            Some((_, _, _, true)) => Err(Error::Preflight("对话已删除".into())),
            Some((chat, run, original, false)) if original == hash => Ok(Some((chat, run))),
            Some(_) => Err(Error::Preflight(
                "submission ID belongs to a different message".into(),
            )),
            None => Ok(None),
        }
    }

    pub(crate) fn ensure_workspace_idle(&self, path: &str) -> Result<()> {
        ensure_workspace_idle(&self.db, path)
    }

    pub(crate) fn admit_chat_turn(&mut self, input: ChatAdmission<'_>) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_workspace_idle(&tx, &input.chat.workspace_path)?;
        let ordinal = if let Some(parent) = input.parent_run_id {
            let (latest, ordinal, released, path): (String, i64, bool, String) = tx.query_row(
                "SELECT t.run_id,t.ordinal,t.released_at IS NOT NULL,c.workspace_path
                 FROM chat_turns t JOIN chats c ON c.id=t.chat_id
                 WHERE t.chat_id=?1 AND c.deleted_at IS NULL ORDER BY t.ordinal DESC LIMIT 1",
                [&input.chat.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
            if latest != parent || !released || path != input.chat.workspace_path {
                return Err(Error::Conflict);
            }
            ordinal + 1
        } else {
            1
        };
        insert_run_definition(&tx, input.run_id, input.goal, input.nodes, input.definition)?;
        if ordinal == 1 {
            tx.execute(
                "INSERT INTO chats(id,title,folder,workspace_kind,workspace_path,workspace_run_id,source_identity,project_id)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                params![input.chat.id, input.chat.title, input.chat.folder, input.chat.workspace_kind,
                    input.chat.workspace_path, input.run_id, input.chat.source_identity, input.chat.project_id],
            )?;
        }
        tx.execute(
            "INSERT INTO chat_turns(run_id,chat_id,ordinal,request_id,request_hash,team_id,team_name,parent_run_id,start_snapshot_id,continuation_json)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![input.run_id,input.chat.id,ordinal,input.request_id,input.request_hash,input.team_id,
                input.team_name,input.parent_run_id,input.start_snapshot_id,input.continuation.map(Value::to_string)],
        )?;
        tx.execute(
            "UPDATE chats SET updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
            [&input.chat.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn ready_chat_workspace(
        &mut self,
        chat: &str,
        run: &str,
        identity: &str,
        branch: Option<&str>,
        snapshot: &str,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE chats SET workspace_identity=?2,branch=?3 WHERE id=?1 AND workspace_run_id=?4",
            params![chat, identity, branch, run],
        )?;
        tx.execute(
            "UPDATE chat_turns SET start_snapshot_id=?2 WHERE run_id=?1",
            params![run, snapshot],
        )?;
        if tx.execute(
            "UPDATE runs SET state='running',revision=revision+1 WHERE id=?1 AND state='created'",
            [run],
        )? == 1
        {
            event(&tx, run, "workspace.attached", None, None, json!({}))?;
            event(&tx, run, "workflow.started", None, None, json!({}))?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn end_chat_run(
        &mut self,
        run: &str,
        snapshot: Option<&str>,
        failure: Option<&str>,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(reason) = failure {
            tx.execute(
                "UPDATE runs SET state='failed',revision=revision+1 WHERE id=?1 AND state IN ('created','provisioning','running')",
                [run],
            )?;
            event(
                &tx,
                run,
                "workflow.failed",
                None,
                None,
                json!({"reason":reason}),
            )?;
        }
        tx.execute(
            "UPDATE chat_turns SET end_snapshot_id=?2,released_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE run_id=?1 AND released_at IS NULL",
            params![run,snapshot],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn chat_recovery_error(&mut self, run: &str, reason: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        event(
            &tx,
            run,
            "workspace.recovery_failed",
            None,
            None,
            json!({"reason":reason}),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn unfinished_chat_turns(&self) -> Result<Vec<String>> {
        let mut query = self
            .db
            .prepare("SELECT run_id FROM chat_turns WHERE released_at IS NULL")?;
        Ok(query
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn apply_chat_cancel(&mut self, run: &str) -> Result<()> {
        let requested: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM control_requests WHERE run_id=?1 AND kind='cancel' AND state='requested')",
            [run],
            |row| row.get(0),
        )?;
        if requested {
            self.apply_cancel(run)?;
        }
        Ok(())
    }

    pub(crate) fn chat_continuation(&self, run: &str) -> Result<Option<Value>> {
        Ok(self
            .db
            .query_row(
                "SELECT continuation_json FROM chat_turns WHERE run_id=?1",
                [run],
                |row| {
                    row.get::<_, Option<String>>(0)?
                        .map(|raw| parse_json(raw, 0))
                        .transpose()
                },
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn chat_processes(&self, run: &str) -> Result<Vec<ProcessIdentity>> {
        let mut query = self.db.prepare(
            "SELECT a.process_pid,a.process_pgid,a.process_started FROM attempts a
             JOIN node_runs n ON n.id=a.node_run_id WHERE n.run_id=?1 AND a.process_pid IS NOT NULL
             UNION
             SELECT process_pid,process_pgid,process_started FROM consultation_processes
             WHERE run_id=?1 AND process_pid IS NOT NULL",
        )?;
        Ok(query
            .query_map([run], |row| {
                Ok(ProcessIdentity {
                    pid: row.get(0)?,
                    pgid: row.get(1)?,
                    started: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn delete_chat(&mut self, chat: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted: Option<bool> = tx
            .query_row(
                "SELECT deleted_at IS NOT NULL FROM chats WHERE id=?1",
                [chat],
                |row| row.get(0),
            )
            .optional()?;
        match deleted {
            None => return Err(Error::Preflight("找不到要删除的对话".into())),
            Some(true) => return Ok(()),
            Some(false) => {}
        }
        let busy: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_turns WHERE chat_id=?1 AND released_at IS NULL)",
            [chat],
            |row| row.get(0),
        )?;
        if busy {
            return Err(Error::Preflight("请等待对话中的任务结束后再删除".into()));
        }
        tx.execute(
            "UPDATE chats SET deleted_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
            [chat],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_chats(&self) -> Result<Vec<ChatSummary>> {
        let mut chats = self.db.prepare(&format!(
            "SELECT {CHAT_COLUMNS} FROM chats c WHERE c.deleted_at IS NULL ORDER BY c.updated_at DESC,c.id DESC"
        ))?;
        let mut turns = self.db.prepare(
            "SELECT t.request_id,r.id,t.parent_run_id,r.goal,t.team_id,t.team_name,r.state,r.outcome,
                    r.created_at,t.released_at IS NOT NULL
             FROM chat_turns t JOIN runs r ON t.run_id=r.id JOIN chats c ON c.id=t.chat_id
             WHERE t.chat_id=?1 ORDER BY t.ordinal",
        )?;
        chats
            .query_map([], chat_row)?
            .map(|record| {
                let chat = record?;
                let items = turns
                    .query_map([&chat.id], |row| {
                        Ok(ChatTurn {
                            request_id: row.get(0)?,
                            run_id: row.get(1)?,
                            parent_run_id: row.get(2)?,
                            goal: row.get(3)?,
                            team_id: row.get(4)?,
                            team_name: row.get(5)?,
                            state: row.get(6)?,
                            outcome: row.get(7)?,
                            created_at: row.get(8)?,
                            ready_for_continuation: row.get(9)?,
                        })
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(ChatSummary {
                    id: chat.id,
                    project_id: chat.project_id,
                    title: chat.title,
                    folder: chat.folder,
                    workspace: chat.workspace_identity.map(|_| chat.workspace_path),
                    workspace_kind: chat.workspace_kind,
                    branch: chat.branch,
                    turns: items,
                })
            })
            .collect()
    }

    pub(crate) fn unreported_chat_results(&self, run: &str) -> Result<Vec<ChatAttemptResult>> {
        let results = self.run_attempt_results(run)?;
        let mut query = self.db.prepare(
            "SELECT attempt_id FROM events WHERE run_id=?1 AND event_type='archmage.progress'",
        )?;
        let reported = query
            .query_map([run], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
        Ok(results
            .into_iter()
            .filter(|result| !reported.contains(&result.attempt_id))
            .collect())
    }

    pub(crate) fn record_archmage_progress(
        &mut self,
        run: &str,
        generation: i64,
        result: &ChatAttemptResult,
        message: &str,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs r JOIN chat_turns t ON t.run_id=r.id
               WHERE r.id=?1 AND r.owner_generation=?2 AND t.released_at IS NULL
               AND r.state IN ('running','completed','blocked'))
             AND NOT EXISTS(SELECT 1 FROM control_requests WHERE run_id=?1 AND kind='cancel' AND state='requested')
             AND NOT EXISTS(SELECT 1 FROM events WHERE run_id=?1 AND attempt_id=?3 AND event_type='archmage.progress')",
            params![run, generation, result.attempt_id], |row| row.get(0),
        )?;
        if active {
            event(
                &tx,
                run,
                "archmage.progress",
                Some(&result.node_id),
                Some(&result.attempt_id),
                json!({"message":message,"artifact_id":result.result_artifact_id}),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn record_archmage_final(&mut self, run: &str, message: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pending: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs r JOIN chat_turns t ON t.run_id=r.id
               WHERE r.id=?1 AND t.released_at IS NULL AND r.state IN ('completed','blocked','failed'))
             AND NOT EXISTS(SELECT 1 FROM events WHERE run_id=?1 AND event_type='archmage.final')",
            [run], |row| row.get(0),
        )?;
        if pending {
            event(
                &tx,
                run,
                "archmage.final",
                None,
                None,
                json!({"message": message}),
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn run_attempt_results(&self, run: &str) -> Result<Vec<ChatAttemptResult>> {
        let mut query = self.db.prepare(
            "SELECT n.id,a.id,a.thread_id,a.result_artifact_id,a.changeset_artifact_id,a.output_json,n.node_key
             FROM attempts a JOIN node_runs n ON n.id=a.node_run_id
             WHERE n.run_id=?1 AND a.state='succeeded' AND a.result_artifact_id IS NOT NULL
             ORDER BY n.ordinal,a.attempt_number",
        )?;
        Ok(query
            .query_map([run], |row| {
                Ok(ChatAttemptResult {
                    node_id: row.get(0)?,
                    attempt_id: row.get(1)?,
                    thread_id: row.get(2)?,
                    result_artifact_id: row.get(3)?,
                    changeset_artifact_id: row.get(4)?,
                    output: parse_json(row.get(5)?, 5)?,
                    capability: row.get(6)?,
                    file_changes: None,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}

fn ensure_workspace_idle(db: &rusqlite::Connection, path: &str) -> Result<()> {
    let mut query = db.prepare(
        "SELECT c.workspace_path,COALESCE(c.workspace_identity,
             CASE WHEN c.workspace_kind='folder' THEN c.source_identity END)
         FROM chat_turns t JOIN chats c ON c.id=t.chat_id
         WHERE t.released_at IS NULL",
    )?;
    let requested = Path::new(path);
    let requested_identity = crate::workspace::directory_identity(requested).ok();
    for existing in query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })? {
        let (existing, active_identity) = existing?;
        let active = Path::new(&existing);
        if requested.starts_with(active)
            || active.starts_with(requested)
            || active_identity
                .as_deref()
                .is_some_and(|identity| has_ancestor_identity(requested, identity))
            || requested_identity
                .as_deref()
                .is_some_and(|identity| has_ancestor_identity(active, identity))
        {
            return Err(Error::Preflight(
                "an overlapping workspace is currently in use".into(),
            ));
        }
    }
    Ok(())
}

fn has_ancestor_identity(path: &Path, identity: &str) -> bool {
    path.ancestors().any(|ancestor| {
        crate::workspace::directory_identity(ancestor).is_ok_and(|candidate| candidate == identity)
    })
}
