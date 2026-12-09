use super::{GitRepository, folder::FolderSnapshot, git, inspect_repository, publish_changeset};
use crate::{
    artifact::ArtifactStore,
    error::{Error, Result},
    store::{Store, WorkspaceRecord},
};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

pub struct WorkspaceSelection {
    pub source: PathBuf,
    pub git: Option<GitRepository>,
}

pub fn inspect_selection(path: &Path) -> Result<WorkspaceSelection> {
    let source = fs::canonicalize(path)
        .map_err(|error| Error::Workspace(format!("cannot open selected folder: {error}")))?;
    directory_identity(&source)?;
    fs::read_dir(&source)
        .map_err(|error| Error::Workspace(format!("cannot read selected folder: {error}")))?;
    // A directory inside a larger repository remains an independently selected folder.
    let git = if source.join(".git").exists() {
        inspect_repository(&source)
            .ok()
            .filter(|repository| repository.root == source)
    } else {
        None
    };
    Ok(WorkspaceSelection { source, git })
}

pub fn directory_identity(path: &Path) -> Result<String> {
    let metadata = fs::metadata(path)
        .map_err(|error| Error::Workspace(format!("cannot access directory: {error}")))?;
    if !metadata.is_dir() {
        return Err(Error::Workspace("workspace must be a directory".into()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        use std::time::UNIX_EPOCH;
        let created = metadata
            .created()?
            .duration_since(UNIX_EPOCH)
            .map_err(|error| Error::Workspace(error.to_string()))?;
        Ok(created.as_nanos().to_string())
    }
}

pub enum ExecutionWorkspace {
    Git(GitRepository),
    Folder(PathBuf),
}

impl ExecutionWorkspace {
    pub fn open(record: &WorkspaceRecord) -> Result<Self> {
        if record.state != "ready" {
            return Err(Error::Workspace("workspace is not ready".into()));
        }
        let path = Path::new(&record.path);
        let identity = record.directory_identity.as_deref();
        if let Some(expected) = identity {
            let actual_path = fs::canonicalize(path)
                .map_err(|error| Error::Workspace(format!("workspace path is missing: {error}")))?;
            if actual_path != path || directory_identity(path)? != expected {
                return Err(Error::Workspace(
                    "workspace directory identity changed".into(),
                ));
            }
        }
        match record.kind.as_str() {
            "folder" if identity.is_some() => Ok(Self::Folder(path.to_path_buf())),
            "git_worktree" => {
                let repository = inspect_repository(path)?;
                if identity.is_some() {
                    let head_ref = git::text(
                        path,
                        &[
                            OsStr::new("rev-parse"),
                            OsStr::new("--symbolic-full-name"),
                            OsStr::new("HEAD"),
                        ],
                    )?;
                    let expected_ref = record.branch_name().map_or_else(
                        || "HEAD".to_owned(),
                        |branch| format!("refs/heads/{branch}"),
                    );
                    if repository.root != path
                        || repository.common_dir != Path::new(&record.common_dir)
                        || head_ref != expected_ref
                        || repository.baseline != record.baseline
                    {
                        return Err(Error::Workspace(
                            "workspace repository, branch or HEAD changed".into(),
                        ));
                    }
                }
                Ok(Self::Git(repository))
            }
            _ => Err(Error::Workspace("invalid workspace record".into())),
        }
    }

    pub fn root(&self) -> &Path {
        match self {
            Self::Git(repository) => &repository.root,
            Self::Folder(path) => path,
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }

    pub fn snapshot(&self) -> Result<Value> {
        let value = match self {
            Self::Git(repository) => serde_json::to_value(super::snapshot(repository)?),
            Self::Folder(path) => serde_json::to_value(FolderSnapshot::capture(path)?),
        };
        value.map_err(|error| Error::Workspace(error.to_string()))
    }

    pub(crate) fn folder_baseline(&self, writable: bool) -> Result<Option<FolderSnapshot>> {
        match (self, writable) {
            (Self::Folder(path), true) => Ok(Some(FolderSnapshot::capture(path)?)),
            _ => Ok(None),
        }
    }

    pub(crate) fn publish_attempt_changeset(
        &self,
        artifacts: &ArtifactStore,
        store: &mut Store,
        attempt_id: &str,
        coder: bool,
        folder_baseline: Option<FolderSnapshot>,
    ) -> Result<Option<String>> {
        match (self, folder_baseline) {
            (Self::Git(repository), _) if coder => {
                let published = publish_changeset(artifacts, store, attempt_id, repository)?;
                Ok(Some(published.manifest_artifact))
            }
            (Self::Folder(path), Some(before)) => {
                let after = FolderSnapshot::capture(path)?;
                let manifest = json!({
                    "schema_version": 1,
                    "kind": "folder",
                    "before_snapshot_id": before.id,
                    "snapshot_id": after.id,
                    "changes": before.changes(&after),
                });
                let bytes = serde_json::to_vec(&manifest)
                    .map_err(|error| Error::Workspace(error.to_string()))?;
                artifacts
                    .publish(store, attempt_id, &bytes, "application/json")
                    .map(Some)
            }
            _ => Ok(None),
        }
    }
}
