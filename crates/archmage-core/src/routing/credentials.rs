use super::{MAX_API_KEY_BYTES, RoutingError};
use std::{
    fs::{self, File, Metadata},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) struct Credentials {
    directory: PathBuf,
}

impl Credentials {
    pub(super) fn new(home: &Path) -> Self {
        Self {
            directory: home.join("routing-credentials"),
        }
    }

    pub(super) fn get(&self, id: &str) -> Result<String, RoutingError> {
        let path = self.path(id)?;
        self.check_directory()?;
        let metadata = fs::symlink_metadata(&path).map_err(read_error)?;
        if !metadata.is_file() || !private_permissions(&metadata) {
            return Err(RoutingError::Config(
                "the saved API key must be a private regular file",
            ));
        }
        let mut key = String::new();
        File::open(path)
            .and_then(|file| {
                file.take((MAX_API_KEY_BYTES + 1) as u64)
                    .read_to_string(&mut key)
            })
            .map_err(read_error)?;
        Ok(key)
    }

    pub(super) fn set(&self, id: &str, key: &str) -> Result<(), RoutingError> {
        let path = self.path(id)?;
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&self.directory)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&self.directory);
        let write_error = |_| RoutingError::Config("Archmage could not save the local API key");
        if let Err(error) = created
            && error.kind() != ErrorKind::AlreadyExists
        {
            return Err(write_error(error));
        }
        self.check_directory()?;

        // NamedTempFile creates an owner-only file on Unix.
        let mut pending = tempfile::NamedTempFile::new_in(&self.directory).map_err(write_error)?;
        pending.write_all(key.as_bytes()).map_err(write_error)?;
        pending.as_file().sync_all().map_err(write_error)?;
        pending
            .persist_noclobber(path)
            .map_err(|error| write_error(error.error))?;
        Ok(())
    }

    pub(super) fn remove(&self, id: &str) {
        if let Ok(path) = self.path(id) {
            let _ = fs::remove_file(path);
        }
    }

    fn path(&self, id: &str) -> Result<PathBuf, RoutingError> {
        let id = Uuid::parse_str(id)
            .map_err(|_| RoutingError::Config("saved credential reference is invalid"))?;
        Ok(self.directory.join(id.to_string()))
    }

    fn check_directory(&self) -> Result<(), RoutingError> {
        let metadata = fs::symlink_metadata(&self.directory).map_err(read_error)?;
        if !metadata.is_dir() || !private_permissions(&metadata) {
            return Err(RoutingError::Config(
                "the routing credential directory must be a private directory",
            ));
        }
        Ok(())
    }
}

fn read_error(error: std::io::Error) -> RoutingError {
    if error.kind() == ErrorKind::NotFound {
        RoutingError::Config("re-enter the API key in Archmage settings to store it locally")
    } else {
        RoutingError::Config("Archmage could not read the local API key")
    }
}

fn private_permissions(_metadata: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        _metadata.permissions().mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
