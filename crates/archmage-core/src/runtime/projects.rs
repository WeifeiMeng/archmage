use super::{ChatFolder, Project, Runtime, chat::path_text};
use crate::{
    error::{Error, Result},
    store::projects::ProjectRecord,
    workspace::directory_identity,
};
use std::path::Path;

impl Runtime {
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        Ok(self
            .store()?
            .projects()?
            .into_iter()
            .map(|record| {
                let current = self.inspect_project_folder(&record).ok();
                let mut summary = record.summary;
                if let Some(current) = current {
                    summary.workspace_kind = current.workspace_kind;
                }
                summary
            })
            .collect())
    }

    pub fn create_project(&self, name: &str, folder: &Path) -> Result<Project> {
        let name = name.trim();
        if !(1..=80).contains(&name.chars().count()) {
            return Err(Error::Preflight(
                "project name must contain 1 to 80 characters".into(),
            ));
        }
        let folder = self.inspect_chat_folder(folder)?;
        let identity = directory_identity(&folder.folder)?;
        let id = uuid::Uuid::new_v4().to_string();
        self.store()?.insert_project(
            &id,
            name,
            path_text(&folder.folder)?,
            &folder.workspace_kind,
            &identity,
        )?;
        Ok(Project {
            id,
            name: name.into(),
            folder: folder.folder,
            workspace_kind: folder.workspace_kind,
        })
    }

    pub fn assign_chat_project(&self, chat_id: &str, project_id: &str) -> Result<()> {
        let mut store = self.store()?;
        let project = store.project(project_id)?;
        self.inspect_project_folder(&project)?;
        store.assign_chat_project(chat_id, &project)
    }

    pub(super) fn inspect_project_folder(&self, project: &ProjectRecord) -> Result<ChatFolder> {
        let folder = self.inspect_chat_folder(&project.summary.folder)?;
        if folder.folder != project.summary.folder
            || directory_identity(&folder.folder)? != project.source_identity
        {
            return Err(Error::Workspace(
                "the project folder was moved or replaced".into(),
            ));
        }
        Ok(folder)
    }
}
