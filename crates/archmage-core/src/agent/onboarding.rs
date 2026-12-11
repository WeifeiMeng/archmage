use std::path::{Path, PathBuf};

use super::{AgentInstance, AgentInstanceInput, AgentService, ConnectionState, ProviderKind};
use crate::{
    error::{Error, Result},
    provider::{codex, deepseek_harness, qoder},
    store::AgentObservation,
};

impl AgentService {
    pub fn managed_dsh_root(&self) -> PathBuf {
        self.data_root.join("agents").join("dsh-python")
    }

    /// Returns enabled instances to verify and whether a compatible installation is present.
    pub async fn discover_provider(
        &self,
        provider: ProviderKind,
        force: bool,
        installed: bool,
    ) -> Result<(Vec<String>, bool)> {
        if !provider.supported() {
            return Err(Error::Preflight("Agent 类型不受支持".into()));
        }

        let instances = self.store()?.agent_instances()?;
        let mut matching = Vec::new();
        let mut verify = Vec::new();
        for instance in instances.iter().filter(|row| row.provider_kind == provider) {
            match self
                .locate_provider(provider, instance.executable_path.as_deref())
                .await
            {
                Ok((path, version)) => {
                    let changed = instance.detected_path.as_ref() != Some(&path)
                        || instance.discovered_version.as_deref() != Some(&version);
                    let needs_verify = instance.enabled
                        && (changed || self.needs_verification(instance, force)?);
                    if (changed || needs_verify)
                        && self.store()?.record_agent_observation_if_current(
                            instance,
                            AgentObservation::Located {
                                version: &version,
                                path: &path,
                            },
                        )?
                        && needs_verify
                    {
                        verify.push(instance.id.clone());
                    }
                    matching.push((path, instance.enabled));
                }
                Err(_) if instance.enabled => {
                    self.store()?.record_agent_observation_if_current(
                        instance,
                        AgentObservation::DiscoveryFailed(
                            "无法找到或启动已配置的 Agent，请检查路径和运行时版本",
                        ),
                    )?;
                }
                Err(_) => {}
            }
        }
        if matching.iter().any(|(_, enabled)| *enabled) {
            return Ok((verify, true));
        }

        for candidate in executable_candidates(provider, &self.managed_dsh_root()) {
            if !candidate.is_file()
                || matching
                    .iter()
                    .any(|(path, _)| same_installation(provider, &candidate, path))
            {
                continue;
            }
            let Ok((path, version)) = inspect(provider, Some(&candidate)).await else {
                continue;
            };

            // Use a stable ID for the first default without replacing any user-configured row.
            let base = format!("{}-local", provider.as_str().replace('_', "-"));
            let existing = self.store()?.agent_instances()?;
            let id = std::iter::once(base.clone())
                .chain((2..).map(|index| format!("{base}-{index}")))
                .find(|id| existing.iter().all(|row| row.id != *id))
                .expect("agent IDs are finite");
            let input = default_instance(provider, path, id.clone());
            if self.store()?.insert_discovered_agent(
                &input,
                &version,
                if installed { "archmage" } else { "local" },
            )? {
                verify.push(id);
            }
            return Ok((verify, true));
        }
        Ok((verify, !matching.is_empty()))
    }

    pub(super) async fn locate_provider(
        &self,
        provider: ProviderKind,
        configured: Option<&Path>,
    ) -> Result<(PathBuf, String)> {
        if let Some(path) = configured {
            return inspect(provider, Some(path)).await;
        }
        for candidate in executable_candidates(provider, &self.managed_dsh_root()) {
            if candidate.is_file()
                && let Ok(found) = inspect(provider, Some(&candidate)).await
            {
                return Ok(found);
            }
        }
        Err(Error::Preflight("未发现兼容的 Agent 安装".into()))
    }

    fn needs_verification(&self, instance: &AgentInstance, force: bool) -> Result<bool> {
        if force {
            return Ok(true);
        }
        match instance.connection_state {
            ConnectionState::Unverified => Ok(true),
            ConnectionState::Failed => Ok(false),
            ConnectionState::Ready => {
                Ok(!self.store()?.agent_verification_is_fresh(&instance.id)?)
            }
        }
    }
}

async fn inspect(provider: ProviderKind, path: Option<&Path>) -> Result<(PathBuf, String)> {
    match provider {
        ProviderKind::Codex => {
            let tools = codex::inspect_executable_at(path, false).await?;
            Ok((tools.binary, tools.version))
        }
        ProviderKind::DeepseekHarness => {
            let tools = deepseek_harness::inspect_at(path).await?;
            let version = deepseek_harness::python_version_label(&tools);
            Ok((tools.python_binary, version))
        }
        ProviderKind::Qoder => {
            let tools = qoder::inspect_at(path).await?;
            Ok((tools.binary, tools.version))
        }
        _ => Err(Error::Preflight("Agent 类型不受支持".into())),
    }
}

fn same_installation(provider: ProviderKind, left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    // Resolve the directory but retain the executable name. Venv Python symlinks
    // commonly point to the same system interpreter and still select different SDKs.
    let resolve = |path: &Path| {
        if provider == ProviderKind::DeepseekHarness {
            Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
        } else {
            path.canonicalize().ok()
        }
    };
    resolve(left)
        .zip(resolve(right))
        .is_some_and(|(left, right)| left == right)
}

fn default_instance(provider: ProviderKind, path: PathBuf, id: String) -> AgentInstanceInput {
    let dsh = provider == ProviderKind::DeepseekHarness;
    let display_name = match provider {
        ProviderKind::Codex => "Codex",
        ProviderKind::DeepseekHarness => "DeepSeek Harness",
        ProviderKind::Qoder => "Qoder",
        _ => provider.as_str(),
    };
    AgentInstanceInput {
        id,
        provider_kind: provider,
        display_name: display_name.into(),
        executable_path: Some(path),
        provider_route: dsh.then(|| "deepseek-official".into()),
        model: dsh.then(|| "deepseek-v4-flash".into()),
        agent_name: None,
        provider_config: serde_json::json!({}),
        enabled: true,
    }
}

pub fn executable_candidates(provider: ProviderKind, managed_dsh_root: &Path) -> Vec<PathBuf> {
    let names: &[&str] = match provider {
        ProviderKind::Codex if cfg!(windows) => &["codex.exe", "codex.cmd"],
        ProviderKind::Codex => &["codex"],
        ProviderKind::Qoder if cfg!(windows) => &["qoder.exe", "qoder.cmd", "qodercli.exe"],
        ProviderKind::Qoder => &["qoder"],
        ProviderKind::DeepseekHarness if cfg!(windows) => &["python.exe", "python3.exe"],
        ProviderKind::DeepseekHarness => &["python3", "python"],
        _ => return Vec::new(),
    };
    let mut dirs = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| {
            std::env::split_paths(&path)
                .filter(|entry| entry.is_absolute())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    if let Some(base) = directories::BaseDirs::new() {
        let home = base.home_dir();
        dirs.extend([
            home.join(".local/bin"),
            home.join("bin"),
            home.join(".codex/bin"),
            home.join(".qoder/bin"),
            home.join(".qoder/entry"),
            home.join(".qoder"),
            home.join(".qodercli/bin"),
            base.data_local_dir().join("Programs/OpenAI/Codex/bin"),
            base.data_local_dir().join("Programs/Qoder/bin"),
        ]);
        if provider == ProviderKind::Codex {
            let nvm = std::env::var_os("NVM_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".nvm"));
            if let Ok(versions) = std::fs::read_dir(nvm.join("versions/node")) {
                let mut bins: Vec<_> = versions
                    .flatten()
                    .map(|entry| entry.path().join("bin"))
                    .collect();
                bins.sort_unstable_by_key(|path| {
                    std::cmp::Reverse(path.metadata().and_then(|meta| meta.modified()).ok())
                });
                dirs.extend(bins);
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(appdata).join("npm"));
        }
    }
    if !cfg!(windows) {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    }
    if provider == ProviderKind::DeepseekHarness {
        dirs.insert(
            0,
            managed_dsh_root.join(if cfg!(windows) { "Scripts" } else { "bin" }),
        );
        if let Some(venv) = std::env::var_os("VIRTUAL_ENV") {
            dirs.insert(
                0,
                PathBuf::from(venv).join(if cfg!(windows) { "Scripts" } else { "bin" }),
            );
        }
    }
    if provider == ProviderKind::Codex
        && let Some(path) = std::env::var_os("CODEX_INSTALL_DIR")
    {
        dirs.push(path.into());
    }
    let mut seen = std::collections::HashSet::new();
    dirs.into_iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_virtual_environments_separate_even_when_python_is_shared() {
        let root = tempfile::tempdir().unwrap();
        let left = root.path().join("left/bin/python");
        let right = root.path().join("right/bin/python");
        assert!(!same_installation(
            ProviderKind::DeepseekHarness,
            &left,
            &right
        ));
        assert!(same_installation(
            ProviderKind::DeepseekHarness,
            &left,
            &left
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn reuses_explicit_instance_and_expires_successful_verification() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().unwrap();
        let executable = root.path().join("custom-codex");
        let write_version = |version| {
            std::fs::write(&executable, format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo {version}; else echo '{}'; fi\n",
                codex::REQUIRED_FLAGS.join(" "),
            )).unwrap();
            std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        };
        write_version("1");
        let service = AgentService::new(root.path().to_path_buf());
        let input = default_instance(
            ProviderKind::Codex,
            executable.clone(),
            "bound-codex".into(),
        );
        service.save(&input).unwrap();
        let (pending, found) = service
            .discover_provider(ProviderKind::Codex, false, false)
            .await
            .unwrap();
        assert!(found && pending.contains(&input.id));
        let mut store = service.store().unwrap();
        let instance = store.agent_instance(&input.id).unwrap();
        assert_eq!(
            instance.detected_path.as_deref(),
            Some(executable.as_path())
        );
        store
            .record_agent_observation_if_current(
                &instance,
                AgentObservation::Ready {
                    version: "1",
                    thread_id: "probe",
                },
            )
            .unwrap();
        service.bind("coder", &input.id).unwrap();
        let (pending, found) = service
            .discover_provider(ProviderKind::Codex, false, false)
            .await
            .unwrap();
        assert!(found && !pending.contains(&input.id));
        store.db.execute(
            "UPDATE agent_instances SET last_verified_at=datetime('now','-24 hours') WHERE id=?1",
            [&input.id],
        ).unwrap();
        let (pending, found) = service
            .discover_provider(ProviderKind::Codex, false, false)
            .await
            .unwrap();
        assert!(found && pending.contains(&input.id));
        write_version("2");
        service
            .discover_provider(ProviderKind::Codex, false, false)
            .await
            .unwrap();
        let snapshot = service.snapshot().unwrap();
        let instance = snapshot
            .instances
            .iter()
            .find(|row| row.id == input.id)
            .unwrap();
        assert_eq!(instance.discovered_version.as_deref(), Some("2"));
        assert_eq!(instance.connection_state, ConnectionState::Unverified);
        assert_eq!(snapshot.instances.len(), 2);
        assert_eq!(
            snapshot
                .bindings
                .iter()
                .find(|row| row.capability == "coder")
                .unwrap()
                .agent_instance_id,
            input.id
        );
    }

    #[test]
    fn persists_discovered_defaults_and_keeps_their_installation_source() {
        let root = tempfile::tempdir().unwrap();
        let service = AgentService::new(root.path().to_path_buf());
        let store = service.store().unwrap();
        for provider in [
            ProviderKind::Codex,
            ProviderKind::DeepseekHarness,
            ProviderKind::Qoder,
        ] {
            let input = default_instance(
                provider,
                PathBuf::from("/tools/agent"),
                format!("{provider}-detected"),
            );
            assert!(
                store
                    .insert_discovered_agent(&input, "1.0", "archmage")
                    .unwrap()
            );
            assert!(
                !store
                    .insert_discovered_agent(&input, "2.0", "local")
                    .unwrap()
            );
            let persisted = store.agent_instance(&input.id).unwrap();
            assert!(persisted.enabled);
            assert_eq!(persisted.provider_kind, provider);
            assert_eq!(persisted.display_name, input.display_name);
            assert_eq!(persisted.detected_path, input.executable_path);
            assert_eq!(persisted.discovered_version.as_deref(), Some("1.0"));
            assert_eq!(persisted.installation_source.as_deref(), Some("archmage"));
        }
    }
}
