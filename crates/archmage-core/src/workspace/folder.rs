use super::SnapshotEntry;
use crate::error::{Error, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Read,
    path::Path,
};

#[derive(Serialize)]
pub(crate) struct FolderSnapshot {
    pub(crate) id: String,
    entries: Vec<SnapshotEntry>,
}

#[derive(Serialize)]
pub(super) struct FileChange<'a> {
    path: &'a str,
    change: &'static str,
    before: Option<&'a SnapshotEntry>,
    after: Option<&'a SnapshotEntry>,
}

impl FolderSnapshot {
    pub(super) fn capture(root: &Path) -> Result<Self> {
        let mut pending = vec![root.to_path_buf()];
        let mut entries = Vec::new();
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(&directory)? {
                let entry = entry?;
                if entry.file_name() == ".git" {
                    continue;
                }
                let path = entry.path();
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    pending.push(path);
                    continue;
                }
                let name = path
                    .strip_prefix(root)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(|| {
                        Error::Workspace("workspace path must be relative UTF-8".into())
                    })?;
                let (kind, content_hash) = if kind.is_symlink() {
                    let target = fs::read_link(&path)?;
                    ("symlink", hash(target.as_os_str().as_encoded_bytes()))
                } else if kind.is_file() {
                    ("file", file_hash(&path)?)
                } else {
                    ("other", String::new())
                };
                entries.push(SnapshotEntry {
                    path: name.into(),
                    kind: kind.into(),
                    content_hash,
                });
            }
        }
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        let manifest =
            serde_json::to_vec(&entries).map_err(|error| Error::Workspace(error.to_string()))?;
        Ok(Self {
            id: hash(&manifest),
            entries,
        })
    }

    pub(super) fn changes<'a>(&'a self, after: &'a Self) -> Vec<FileChange<'a>> {
        let before = by_path(&self.entries);
        let after = by_path(&after.entries);
        let paths: BTreeSet<_> = before.keys().chain(after.keys()).copied().collect();
        paths
            .into_iter()
            .filter_map(|path| {
                let before = before.get(path).copied();
                let after = after.get(path).copied();
                let change = match (before, after) {
                    (None, Some(_)) => "added",
                    (Some(_), None) => "deleted",
                    (Some(left), Some(right)) if left != right => "modified",
                    _ => return None,
                };
                Some(FileChange {
                    path,
                    change,
                    before,
                    after,
                })
            })
            .collect()
    }
}

fn by_path(entries: &[SnapshotEntry]) -> BTreeMap<&str, &SnapshotEntry> {
    entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect()
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn file_hash(path: &Path) -> Result<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(Error::Workspace(
            "workspace file changed during snapshot".into(),
        ));
    }
    let mut digest = Sha256::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_changeset_is_relative_to_the_start_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for path in ["keep", "modify", "remove"] {
            fs::write(root.join(path), b"old").unwrap();
        }
        let initial = FolderSnapshot::capture(root).unwrap();

        fs::write(root.join("add"), b"added").unwrap();
        fs::write(root.join("modify"), b"changed").unwrap();
        fs::remove_file(root.join("remove")).unwrap();
        let final_state = FolderSnapshot::capture(root).unwrap();

        let changes: Vec<_> = initial
            .changes(&final_state)
            .into_iter()
            .map(|change| (change.path, change.change))
            .collect();
        assert_eq!(
            changes,
            [
                ("add", "added"),
                ("modify", "modified"),
                ("remove", "deleted")
            ]
        );
    }
}
