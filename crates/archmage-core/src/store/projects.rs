use super::Store;
use crate::error::{Error, Result};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    pub workspace_kind: String,
}

pub(crate) struct ProjectRecord {
    pub summary: Project,
    pub source_identity: String,
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<ProjectRecord> {
    Ok(ProjectRecord {
        summary: Project {
            id: row.get(0)?,
            name: row.get(1)?,
            folder: PathBuf::from(row.get::<_, String>(2)?),
            workspace_kind: row.get(3)?,
        },
        source_identity: row.get(4)?,
    })
}

impl Store {
    pub(crate) fn projects(&self) -> Result<Vec<ProjectRecord>> {
        let mut query = self.db.prepare(
            "SELECT id,name,folder,workspace_kind,source_identity FROM projects
             ORDER BY name COLLATE NOCASE,id",
        )?;
        Ok(query
            .query_map([], project_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn project(&self, id: &str) -> Result<ProjectRecord> {
        self.db
            .query_row(
                "SELECT id,name,folder,workspace_kind,source_identity FROM projects WHERE id=?1",
                [id],
                project_row,
            )
            .optional()?
            .ok_or_else(|| Error::Preflight("project does not exist".into()))
    }

    pub(crate) fn insert_project(
        &self,
        id: &str,
        name: &str,
        folder: &str,
        workspace_kind: &str,
        identity: &str,
    ) -> Result<()> {
        if self.db.execute(
            "INSERT INTO projects(id,name,folder,workspace_kind,source_identity)
             VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING",
            params![id, name, folder, workspace_kind, identity],
        )? != 1
        {
            return Err(Error::Preflight(
                "this folder already belongs to a project".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn assign_chat_project(
        &mut self,
        chat_id: &str,
        project: &ProjectRecord,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (folder, identity, assigned): (String, String, Option<String>) = tx
            .query_row(
                "SELECT folder,source_identity,project_id FROM chats WHERE id=?1 AND deleted_at IS NULL",
                [chat_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| Error::Preflight("chat does not exist".into()))?;
        if project.summary.folder.as_os_str() != folder.as_str()
            || project.source_identity != identity
        {
            return Err(Error::Preflight(
                "chat and project must use the same folder".into(),
            ));
        }
        if let Some(assigned) = assigned {
            if assigned == project.summary.id {
                return Ok(());
            }
            return Err(Error::Preflight("chat already belongs to a project".into()));
        }
        tx.execute(
            "UPDATE chats SET project_id=?2 WHERE id=?1",
            params![chat_id, project.summary.id],
        )?;
        tx.commit()?;
        Ok(())
    }
}
