use super::RoutingError;

pub(super) enum Credentials {
    System,
    #[cfg(test)]
    Memory(std::sync::Mutex<std::collections::HashMap<String, String>>),
}

impl Credentials {
    pub(super) fn system() -> Self {
        Self::System
    }

    #[cfg(test)]
    pub(super) fn memory() -> Self {
        Self::Memory(Default::default())
    }

    pub(super) fn get(&self, id: &str) -> Result<String, RoutingError> {
        match self {
            Self::System => platform::get(id),
            #[cfg(test)]
            Self::Memory(values) => {
                values
                    .lock()
                    .unwrap()
                    .get(id)
                    .cloned()
                    .ok_or(RoutingError::Config(
                        "the saved API credential is unavailable",
                    ))
            }
        }
    }

    pub(super) fn set(&self, id: &str, key: &str) -> Result<(), RoutingError> {
        match self {
            Self::System => platform::set(id, key),
            #[cfg(test)]
            Self::Memory(values) => {
                values.lock().unwrap().insert(id.into(), key.into());
                Ok(())
            }
        }
    }

    pub(super) fn remove(&self, id: &str) {
        match self {
            Self::System => platform::remove(id),
            #[cfg(test)]
            Self::Memory(values) => {
                values.lock().unwrap().remove(id);
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod platform {
    use super::RoutingError;

    fn entry(id: &str) -> Result<keyring::Entry, RoutingError> {
        keyring::Entry::new("dev.archmage.routing", id)
            .map_err(|_| RoutingError::Config("the OS credential store is unavailable"))
    }

    pub(super) fn get(id: &str) -> Result<String, RoutingError> {
        entry(id)?
            .get_password()
            .map_err(|_| RoutingError::Config("the saved API credential is unavailable"))
    }

    pub(super) fn set(id: &str, key: &str) -> Result<(), RoutingError> {
        entry(id)?
            .set_password(key)
            .map_err(|_| RoutingError::Config("the OS credential store could not save the API key"))
    }

    pub(super) fn remove(id: &str) {
        if let Ok(entry) = entry(id) {
            let _ = entry.delete_credential();
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    use super::RoutingError;

    pub(super) fn get(_id: &str) -> Result<String, RoutingError> {
        Err(RoutingError::Config(
            "the OS credential store is unsupported on this platform",
        ))
    }

    pub(super) fn set(_id: &str, _key: &str) -> Result<(), RoutingError> {
        Err(RoutingError::Config(
            "the OS credential store is unsupported on this platform",
        ))
    }

    pub(super) fn remove(_id: &str) {}
}
