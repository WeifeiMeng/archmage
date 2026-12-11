use super::{AgentInstance, AgentService, ProviderKind};
use crate::{
    error::{Error, Result},
    provider::{codex, qoder},
    store::{AgentObservation, Store},
};
use std::{collections::BTreeMap, ffi::OsString, io::Write, process::Stdio, time::Duration};

pub(crate) const AUTH_REQUIRED: &str = "需要认证，请重新登录或更新凭据";

fn credential_variable(provider: ProviderKind) -> Result<&'static str> {
    match provider {
        ProviderKind::Codex => Ok("CODEX_API_KEY"),
        ProviderKind::DeepseekHarness => Ok("DEEPSEEK_API_KEY"),
        ProviderKind::Qoder => Ok("QODER_PERSONAL_ACCESS_TOKEN"),
        _ => Err(Error::Preflight("当前 Agent 不支持保存凭据".into())),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn keyring_entry(reference: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("dev.archmage.agent", reference)
        .map_err(|_| Error::Preflight("系统凭据库不可用".into()))
}

fn save(reference: &str, credential: &str) -> Result<()> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    return keyring_entry(reference)?
        .set_password(credential)
        .map_err(|_| Error::Preflight("系统凭据库无法保存 Agent 凭据".into()));
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (reference, credential);
        Err(Error::Preflight("系统凭据库不可用".into()))
    }
}

fn load(reference: &str) -> Result<String> {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    return keyring_entry(reference)?
        .get_password()
        .map_err(|error| match error {
            keyring::Error::NoEntry => Error::Preflight(AUTH_REQUIRED.into()),
            _ => Error::Preflight("系统凭据库无法读取 Agent 凭据".into()),
        });
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = reference;
        Err(Error::Preflight("系统凭据库不可用".into()))
    }
}

pub(super) fn remove(reference: Option<&str>) {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    if let Some(reference) = reference.filter(|reference| !reference.starts_with("native:"))
        && let Ok(entry) = keyring_entry(reference)
    {
        let _ = entry.delete_credential();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    let _ = reference;
}

impl AgentService {
    pub fn save_credential(&self, id: &str, credential: &str) -> Result<()> {
        let store = self.store()?;
        let instance = store.agent_instance(id)?;
        credential_variable(instance.provider_kind)?;
        let credential = credential.trim();
        if credential.is_empty()
            || credential.len() > 4096
            || !credential.bytes().all(|byte| byte.is_ascii_graphic())
            || credential.contains(['"', '\\'])
        {
            return Err(Error::Preflight("请输入有效的 API Key 或 Token".into()));
        }
        if !instance.enabled {
            return Err(Error::Preflight("请先启用此 Agent".into()));
        }
        let reference = uuid::Uuid::new_v4().to_string();
        save(&reference, credential)?;
        if let Err(error) = store.update_agent_credential(&instance, &reference) {
            remove(Some(&reference));
            return Err(error);
        }
        remove(instance.credential_ref.as_deref());
        Ok(())
    }

    pub async fn login_native(&self, id: &str) -> Result<()> {
        let instance = self.store()?.agent_instance(id)?;
        if !instance.enabled {
            return Err(Error::Preflight("请先启用此 Agent".into()));
        }
        let binary = match instance.provider_kind {
            ProviderKind::Codex => {
                codex::inspect_executable_at(instance.execution_path(), false)
                    .await?
                    .binary
            }
            ProviderKind::Qoder => qoder::inspect_at(instance.execution_path()).await?.binary,
            _ => return Err(Error::Preflight("此 Agent 使用 API Key 认证".into())),
        };
        // Provider owns the browser flow and its persisted login. Never forward its output.
        let mut command = tokio::process::Command::new(&binary);
        if instance.provider_kind == ProviderKind::Codex {
            command.envs(codex::launch_environment(&binary, &BTreeMap::new()));
        }
        command
            .arg("login")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let status = tokio::time::timeout(Duration::from_secs(300), command.status())
            .await
            .map_err(|_| Error::Preflight("登录超时，请重试".into()))?
            .map_err(|_| Error::Preflight("无法启动 Agent 登录".into()))?;
        if !status.success() {
            return Err(Error::Preflight("登录未完成，请重试或填写凭据".into()));
        }
        let reference = format!("native:{}", uuid::Uuid::new_v4());
        self.store()?
            .update_agent_credential(&instance, &reference)?;
        remove(instance.credential_ref.as_deref());
        Ok(())
    }
}

pub(crate) fn execution_identity(
    store: &Store,
    id: &str,
    provider: ProviderKind,
) -> Result<Option<AgentInstance>> {
    // An older frozen binding can refer to an instance deleted since that run started.
    match store.agent_instance(id) {
        Ok(instance) if instance.provider_kind == provider => Ok(Some(instance)),
        Ok(_) | Err(Error::Storage(rusqlite::Error::QueryReturnedNoRows)) => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn run_environment(
    store: &mut Store,
    instance: Option<&AgentInstance>,
) -> Result<BTreeMap<OsString, OsString>> {
    let result = instance
        .map(environment)
        .transpose()
        .map(Option::unwrap_or_default);
    if let Err(error) = &result {
        record_run_auth_failure(store, instance, error)?;
    }
    result
}

pub(crate) fn record_run_auth_failure(
    store: &mut Store,
    instance: Option<&AgentInstance>,
    error: &Error,
) -> Result<()> {
    if let Some(instance) = instance
        && failure_summary(&error.to_string()) == Some(AUTH_REQUIRED)
    {
        store.record_agent_observation_if_current(
            instance,
            AgentObservation::Failed(AUTH_REQUIRED),
        )?;
    }
    Ok(())
}

pub(crate) fn environment(instance: &AgentInstance) -> Result<BTreeMap<OsString, OsString>> {
    if let Some(reference) = instance
        .credential_ref
        .as_deref()
        .filter(|reference| !reference.starts_with("native:"))
    {
        let variable = credential_variable(instance.provider_kind)?;
        return Ok(BTreeMap::from([(variable.into(), load(reference)?.into())]));
    }
    let variable = credential_variable(instance.provider_kind)?;
    Ok(std::env::var_os(variable)
        .map(|value| (variable.into(), value))
        .into_iter()
        .collect())
}

pub(crate) fn failure_summary(message: &str) -> Option<&'static str> {
    let lower = message.to_ascii_lowercase();
    if [
        "需要认证",
        "unauthorized",
        "authentication required",
        "authentication failed",
        "authentication error",
        "authentication_error",
        "auth_required",
        "invalid_api_key",
        "invalid_grant",
        "invalid api key",
        "incorrect api key",
        "invalid token",
        "token expired",
        "expired token",
        "not logged in",
        "please log in",
        "please login",
        "missing api key",
        "no api key",
        "api key not found",
        "status code: 401",
        "status code 401",
        "http 401",
        "401 unauthorized",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Some(AUTH_REQUIRED);
    }
    if [
        "http 429",
        "429 too many requests",
        "rate limit",
        "quota",
        "insufficient balance",
        "模型请求受限",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Some("模型请求受限，请检查额度或稍后重试");
    }
    if [
        "model not found",
        "model is not supported",
        "model does not exist",
        "model_not_found",
        "模型不可用",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Some("模型不可用，请检查 Agent 的模型设置");
    }
    if [
        "network error",
        "连接失败",
        "connection refused",
        "could not resolve",
        "timed out",
        "dns error",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Some("连接失败，请检查网络后重试");
    }
    if lower.contains("requires an available os sandbox") || lower.contains("系统沙箱") {
        return Some("此平台缺少 Qoder 执行所需的系统沙箱");
    }
    None
}

pub(crate) fn message_or_default(error: &Error, fallback: &'static str) -> &'static str {
    if error.to_string().contains("系统凭据库") {
        return "系统凭据库无法读取 Agent 凭据";
    }
    failure_summary(&error.to_string()).unwrap_or(fallback)
}

pub(crate) fn secret<'a>(
    environment: &'a BTreeMap<OsString, OsString>,
    provider: ProviderKind,
) -> Option<&'a str> {
    let variable = credential_variable(provider).ok()?;
    if let Some(value) = environment.get(std::ffi::OsStr::new(variable)) {
        return value.to_str().filter(|value| !value.is_empty());
    }
    None
}

pub(crate) fn redact(bytes: &[u8], secret: Option<&str>) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len());
    let mut redactor = DiagnosticRedactor::new(secret);
    redactor.write(&mut result, bytes).expect("Vec write");
    redactor.finish(&mut result).expect("Vec write");
    result
}

pub(crate) fn redact_message(message: &str, secret: Option<&str>) -> String {
    if let Some(secret) = secret {
        return message.replace(secret, "[redacted]");
    }
    message.to_owned()
}

pub(crate) struct DiagnosticRedactor<'a> {
    secret: Option<&'a [u8]>,
    pending: Vec<u8>,
}

impl<'a> DiagnosticRedactor<'a> {
    pub(crate) fn new(secret: Option<&'a str>) -> Self {
        Self {
            secret: secret.filter(|value| !value.is_empty()).map(str::as_bytes),
            pending: Vec::new(),
        }
    }

    pub(crate) fn write(&mut self, output: &mut impl Write, bytes: &[u8]) -> std::io::Result<()> {
        let Some(secret) = self.secret else {
            return output.write_all(bytes);
        };
        self.pending.extend_from_slice(bytes);
        let limit = self.pending.len().saturating_sub(secret.len() - 1);
        let mut offset = 0;
        let mut start = 0;
        while offset < limit {
            if self.pending[offset..].starts_with(secret) {
                output.write_all(&self.pending[start..offset])?;
                output.write_all(b"[redacted]")?;
                offset += secret.len();
                start = offset;
            } else {
                offset += 1;
            }
        }
        output.write_all(&self.pending[start..offset])?;
        self.pending.drain(..offset);
        Ok(())
    }

    pub(crate) fn finish(self, output: &mut impl Write) -> std::io::Result<()> {
        output.write_all(&self.pending)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_only_authentication_failures_as_reauthentication() {
        assert_eq!(
            failure_summary("HTTP 401: invalid API key sk-secret"),
            Some("需要认证，请重新登录或更新凭据"),
        );
        assert_eq!(
            failure_summary("HTTP 429: quota exceeded"),
            Some("模型请求受限，请检查额度或稍后重试"),
        );
        assert_eq!(
            failure_summary("permission denied reading the workspace"),
            None
        );
    }

    #[test]
    fn saved_credential_rotation_rejects_a_prior_verification_and_run_failure() {
        let data = tempfile::tempdir().unwrap();
        let service = AgentService::new(data.path().to_path_buf());
        let mut store = service.store().unwrap();
        let original = store.agent_instance("codex-default").unwrap();
        store
            .update_agent_credential(&original, "original-reference")
            .unwrap();
        let stale = store.agent_instance("codex-default").unwrap();
        store
            .update_agent_credential(&stale, "updated-reference")
            .unwrap();
        assert!(
            !store
                .record_agent_observation_if_current(
                    &stale,
                    AgentObservation::Ready {
                        version: "one",
                        thread_id: "outdated"
                    }
                )
                .unwrap()
        );
        record_run_auth_failure(
            &mut store,
            Some(&stale),
            &Error::Preflight("invalid API key".into()),
        )
        .unwrap();
        let current = store.agent_instance("codex-default").unwrap();
        assert_eq!(
            current.connection_state,
            super::super::ConnectionState::Unverified
        );
        assert!(current.has_saved_credential);
        let view = serde_json::to_string(&current).unwrap();
        assert!(view.contains("\"hasSavedCredential\":true"));
        assert!(!view.contains("updated-reference"));
        record_run_auth_failure(
            &mut store,
            Some(&current),
            &Error::Preflight("invalid API key".into()),
        )
        .unwrap();
        assert_eq!(
            store
                .agent_instance("codex-default")
                .unwrap()
                .last_error
                .as_deref(),
            Some(AUTH_REQUIRED)
        );
    }

    #[test]
    fn strips_credentials_even_when_diagnostics_are_written_in_chunks() {
        let mut log = Vec::new();
        let mut stream = DiagnosticRedactor::new(Some("sk-example"));
        stream.write(&mut log, b"error sk-ex").unwrap();
        stream.write(&mut log, b"ample invalid\n").unwrap();
        stream.finish(&mut log).unwrap();
        assert_eq!(log, b"error [redacted] invalid\n");
    }
}
