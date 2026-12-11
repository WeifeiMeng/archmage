use crate::{
    agent::ProviderKind,
    error::{Error, Result},
    process::ProcessIdentity,
    provider::{codex, progress::ProviderProgress},
};
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf, sync::Mutex, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderLifecycle {
    Spawned(ProcessIdentity),
    Progress(ProviderProgress),
}

#[derive(Clone, Debug)]
pub struct ProviderExecution {
    pub provider_kind: ProviderKind,
    pub executable_path: Option<PathBuf>,
    pub model: Option<String>,
    pub repository: PathBuf,
    pub schema_path: PathBuf,
    pub result_path: PathBuf,
    pub diagnostics_dir: PathBuf,
    pub sandbox: codex::Sandbox,
    pub deadline: Duration,
    pub max_line_bytes: usize,
    pub max_stream_bytes: usize,
    pub max_result_bytes: usize,
}

#[derive(Debug)]
pub struct ProviderOutcome {
    pub conversation_id: String,
    pub result: serde_json::Value,
}

pub async fn invoke(
    execution: &ProviderExecution,
    prompt: &[u8],
    observer: impl FnMut(ProviderLifecycle) -> Result<()> + Send,
) -> Result<ProviderOutcome> {
    invoke_in_workspace(execution, prompt, false, observer).await
}

pub(crate) async fn invoke_in_workspace(
    execution: &ProviderExecution,
    prompt: &[u8],
    folder: bool,
    observer: impl FnMut(ProviderLifecycle) -> Result<()> + Send,
) -> Result<ProviderOutcome> {
    invoke_with_environment(execution, prompt, folder, BTreeMap::new(), observer).await
}

pub(crate) async fn invoke_with_environment(
    execution: &ProviderExecution,
    prompt: &[u8],
    folder: bool,
    environment: BTreeMap<OsString, OsString>,
    observer: impl FnMut(ProviderLifecycle) -> Result<()> + Send,
) -> Result<ProviderOutcome> {
    let observer = Mutex::new(observer);
    match execution.provider_kind {
        ProviderKind::Codex => {
            let tools =
                codex::inspect_executable_at(execution.executable_path.as_deref(), folder).await?;
            let mut invocation = codex::CodexInvocation::new(
                execution.repository.clone(),
                execution.schema_path.clone(),
                execution.result_path.clone(),
                execution.diagnostics_dir.clone(),
                execution.sandbox,
            );
            invocation.model = execution.model.clone();
            invocation.environment = environment;
            invocation.deadline = execution.deadline;
            invocation.max_line_bytes = execution.max_line_bytes;
            invocation.max_stream_bytes = execution.max_stream_bytes;
            invocation.max_result_bytes = execution.max_result_bytes;
            if folder {
                invocation.extra_args.push(codex::FOLDER_FLAG.into());
            }
            let outcome = codex::invoke_with_binary(
                &tools.binary,
                &tools.version,
                &invocation,
                prompt,
                |identity| {
                    (observer.lock().expect("provider observer lock"))(ProviderLifecycle::Spawned(
                        identity.clone(),
                    ))
                },
                |progress| {
                    (observer.lock().expect("provider observer lock"))(ProviderLifecycle::Progress(
                        progress.clone(),
                    ))
                },
            )
            .await?;
            Ok(ProviderOutcome {
                conversation_id: outcome.thread_id,
                result: outcome.result,
            })
        }
        ProviderKind::DeepseekHarness | ProviderKind::Qoder => Err(Error::Preflight(format!(
            "{} execution requires the Runtime provider session pool",
            execution.provider_kind
        ))),
        kind => Err(Error::Preflight(format!(
            "{kind} provider is not supported yet"
        ))),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[tokio::test]
    async fn codex_folder_mode_keeps_workspace_write_sandbox() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("ordinary folder");
        fs::create_dir(&folder).unwrap();
        let schema = temp.path().join("schema.json");
        fs::write(&schema, b"{}").unwrap();
        let binary = temp.path().join("fake-codex");
        fs::write(
            &binary,
            r#"#!/bin/sh
if [ "$1" = --version ]; then
    echo 'codex test'
    exit 0
fi
if [ "$2" = --help ]; then
    echo '--cd --sandbox --skip-git-repo-check --json --output-schema --output-last-message'
    exit 0
fi
skip=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --skip-git-repo-check) skip=1 ;;
        --sandbox) shift; sandbox="$1" ;;
        --output-last-message) shift; output="$1" ;;
    esac
    shift
done
[ "$skip" -eq 1 ] && [ "$sandbox" = workspace-write ] || exit 42
cat >/dev/null
printf '{"ok":true}' > "$output"
printf '%s\n' '{"type":"thread.started","thread_id":"folder"}' '{"type":"turn.completed"}'
"#,
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let invocation = ProviderExecution {
            provider_kind: ProviderKind::Codex,
            executable_path: Some(binary),
            model: None,
            repository: folder,
            schema_path: schema,
            result_path: temp.path().join("result.json"),
            diagnostics_dir: temp.path().join("diagnostics"),
            sandbox: codex::Sandbox::WorkspaceWrite,
            deadline: Duration::from_secs(5),
            max_line_bytes: 1024,
            max_stream_bytes: 2048,
            max_result_bytes: 1024,
        };

        let outcome = invoke_in_workspace(&invocation, b"task", true, |_| Ok(()))
            .await
            .unwrap();

        assert_eq!(outcome.conversation_id, "folder");
        assert!(!invocation.repository.join(".git").exists());
    }
}
