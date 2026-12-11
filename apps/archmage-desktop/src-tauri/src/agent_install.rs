use archmage_core::{
    agent::ProviderKind,
    provider::{codex, deepseek_harness, qoder},
};
use serde::Serialize;

const CODEX_DOCS: &str = "https://github.com/openai/codex#quickstart";
const DSH_DOCS: &str =
    "https://github.com/deepseek-ai/deepseek-harness/blob/master/python/sdk/README.md";
const QODER_DOCS: &str = "https://docs.qoder.com/cli/installation";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInstallGuidance {
    pub provider_kind: ProviderKind,
    pub platform: String,
    pub architecture: String,
    pub supported: bool,
    pub automatic_install: bool,
    pub detected: bool,
    pub prerequisite: Option<String>,
    pub command: Option<String>,
    pub documentation_url: String,
    pub unsupported_reason: Option<String>,
}

pub fn resolve(
    provider_kind: ProviderKind,
    platform: &str,
    architecture: &str,
    macos_major: Option<u32>,
    detected: bool,
) -> AgentInstallGuidance {
    let (supported, prerequisite, command, documentation_url, unsupported_reason) =
        match provider_kind {
            ProviderKind::Codex => match platform {
                "macos" => (
                    true,
                    None,
                    Some("curl -fsSL https://chatgpt.com/codex/install.sh | sh".into()),
                    CODEX_DOCS,
                    None,
                ),
                "windows" => (
                    true,
                    None,
                    Some("powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\"".into()),
                    CODEX_DOCS,
                    None,
                ),
                _ => (
                    false,
                    None,
                    None,
                    CODEX_DOCS,
                    Some("当前安装指引仅覆盖 macOS 和 Windows。".into()),
                ),
            },
            ProviderKind::DeepseekHarness => {
                let supported = platform == "macos"
                    && architecture == "aarch64"
                    && macos_major.is_some_and(|major| major >= 14);
                let reason = if supported {
                    None
                } else if platform == "windows" {
                    Some("当前 DeepSeek Harness Python SDK 暂不支持 Windows Agent。".into())
                } else if platform == "macos" && architecture != "aarch64" {
                    Some("当前 DeepSeek Harness Python SDK 仅支持 Apple Silicon Mac。".into())
                } else if platform == "macos" {
                    Some("DeepSeek Harness Python SDK 需要 macOS 14 或更高版本。".into())
                } else {
                    Some("当前安装指引仅覆盖受支持的 Apple Silicon Mac。".into())
                };
                (
                    supported,
                    Some("Python 3.10 或更高版本".into()),
                    supported.then(|| "python3 -m pip install deepseek-harness-sdk".into()),
                    DSH_DOCS,
                    reason,
                )
            }
            ProviderKind::Qoder => {
                let supported = matches!(platform, "macos" | "linux")
                    || (platform == "windows" && architecture != "aarch64");
                let command = match platform {
                    "macos" | "linux" => Some("curl -fsSL https://qoder.com/install | bash".into()),
                    "windows" if architecture != "aarch64" => {
                        Some("irm https://qoder.com/install.ps1 | iex".into())
                    }
                    _ => None,
                };
                (
                    supported,
                    None,
                    command,
                    QODER_DOCS,
                    (!supported).then(|| {
                        if platform == "windows" && architecture == "aarch64" {
                            "Qoder CLI 当前不支持 Windows ARM64。".into()
                        } else {
                            "当前 Qoder CLI 安装指引仅覆盖 macOS、Linux 和 Windows。".into()
                        }
                    }),
                )
            }
            _ => (
                false,
                None,
                None,
                "https://github.com/",
                Some("该 Provider 尚未提供安装指引。".into()),
            ),
        };

    AgentInstallGuidance {
        provider_kind,
        platform: platform.into(),
        architecture: architecture.into(),
        supported,
        automatic_install: automatic_install_supported(
            provider_kind,
            platform,
            architecture,
            macos_major,
        ),
        detected,
        prerequisite,
        command,
        documentation_url: documentation_url.into(),
        unsupported_reason,
    }
}

pub async fn list() -> Vec<AgentInstallGuidance> {
    let platform = std::env::consts::OS;
    let architecture = std::env::consts::ARCH;
    let macos_major = macos_major_version();
    let codex_detected = codex::find_executable("codex").is_ok();
    let dsh_supported = platform == "macos"
        && architecture == "aarch64"
        && macos_major.is_some_and(|major| major >= 14);
    let dsh_detected = if dsh_supported {
        deepseek_harness::inspect_at(None).await.is_ok()
    } else {
        false
    };
    let qoder_detected = qoder::inspect_at(None).await.is_ok();

    vec![
        resolve(
            ProviderKind::Codex,
            platform,
            architecture,
            macos_major,
            codex_detected,
        ),
        resolve(
            ProviderKind::DeepseekHarness,
            platform,
            architecture,
            macos_major,
            dsh_detected,
        ),
        resolve(
            ProviderKind::Qoder,
            platform,
            architecture,
            macos_major,
            qoder_detected,
        ),
    ]
}

#[cfg(target_os = "macos")]
fn macos_major_version() -> Option<u32> {
    let output = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()?;
    output.status.success().then_some(())?;
    String::from_utf8(output.stdout)
        .ok()?
        .trim()
        .split('.')
        .next()?
        .parse()
        .ok()
}

#[cfg(not(target_os = "macos"))]
fn macos_major_version() -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::resolve;
    use archmage_core::agent::ProviderKind;

    #[test]
    fn resolves_codex_installers_for_macos_and_windows() {
        assert_eq!(
            resolve(ProviderKind::Codex, "macos", "aarch64", Some(14), false)
                .command
                .as_deref(),
            Some("curl -fsSL https://chatgpt.com/codex/install.sh | sh")
        );
        assert_eq!(
            resolve(ProviderKind::Codex, "windows", "x86_64", None, false)
                .command
                .as_deref(),
            Some(
                "powershell -ExecutionPolicy ByPass -c \"irm https://chatgpt.com/codex/install.ps1 | iex\""
            )
        );
    }

    #[test]
    fn limits_deepseek_harness_to_supported_macs() {
        let supported = resolve(
            ProviderKind::DeepseekHarness,
            "macos",
            "aarch64",
            Some(14),
            false,
        );
        assert!(supported.supported);
        assert_eq!(
            supported.command.as_deref(),
            Some("python3 -m pip install deepseek-harness-sdk")
        );
        assert!(
            !resolve(
                ProviderKind::DeepseekHarness,
                "windows",
                "x86_64",
                None,
                false
            )
            .supported
        );
        assert!(
            !resolve(
                ProviderKind::DeepseekHarness,
                "macos",
                "x86_64",
                Some(14),
                false
            )
            .supported
        );
        assert!(
            !resolve(
                ProviderKind::DeepseekHarness,
                "macos",
                "aarch64",
                Some(13),
                false
            )
            .supported
        );
    }

    #[test]
    fn resolves_qoder_installers_for_supported_platforms() {
        assert_eq!(
            resolve(ProviderKind::Qoder, "macos", "aarch64", Some(14), false)
                .command
                .as_deref(),
            Some("curl -fsSL https://qoder.com/install | bash")
        );
        assert_eq!(
            resolve(ProviderKind::Qoder, "windows", "x86_64", None, false)
                .command
                .as_deref(),
            Some("irm https://qoder.com/install.ps1 | iex")
        );
        assert!(!resolve(ProviderKind::Qoder, "windows", "aarch64", None, false).supported);
    }
}

#[cfg(test)]
#[test]
fn automatic_install_follows_the_approved_platform_matrix() {
    assert!(automatic_install_supported(
        ProviderKind::Codex,
        "macos",
        "aarch64",
        Some(14)
    ));
    assert!(automatic_install_supported(
        ProviderKind::Qoder,
        "windows",
        "x86_64",
        None
    ));
    assert!(!automatic_install_supported(
        ProviderKind::Qoder,
        "windows",
        "aarch64",
        None
    ));
    assert!(!automatic_install_supported(
        ProviderKind::Qoder,
        "linux",
        "x86_64",
        None
    ));
    assert!(automatic_install_supported(
        ProviderKind::DeepseekHarness,
        "macos",
        "aarch64",
        Some(14)
    ));
    assert!(!automatic_install_supported(
        ProviderKind::DeepseekHarness,
        "macos",
        "aarch64",
        Some(13)
    ));
}

fn automatic_install_supported(
    provider: ProviderKind,
    platform: &str,
    architecture: &str,
    macos_major: Option<u32>,
) -> bool {
    match provider {
        ProviderKind::Codex => {
            matches!(platform, "macos" | "windows") && matches!(architecture, "aarch64" | "x86_64")
        }
        ProviderKind::Qoder => {
            (platform == "macos" && matches!(architecture, "aarch64" | "x86_64"))
                || (platform == "windows" && architecture == "x86_64")
        }
        ProviderKind::DeepseekHarness => {
            platform == "macos"
                && architecture == "aarch64"
                && macos_major.is_some_and(|major| major >= 14)
        }
        _ => false,
    }
}

use archmage_core::{
    agent::{AgentService, onboarding::executable_candidates},
    process,
};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::sync::watch;

pub async fn install(
    service: &AgentService,
    provider: ProviderKind,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let platform = std::env::consts::OS;
    if !automatic_install_supported(
        provider,
        platform,
        std::env::consts::ARCH,
        macos_major_version(),
    ) {
        return Err("当前平台不支持此 Agent 的一键安装".into());
    }
    let work = tempfile::tempdir().map_err(|_| "无法创建安装临时目录")?;
    if provider == ProviderKind::DeepseekHarness {
        return install_dsh(&service.managed_dsh_root(), work.path(), cancel).await;
    }

    let qoder = provider == ProviderKind::Qoder;
    let env = [("CODEX_NON_INTERACTIVE".into(), "1".into())];
    if platform == "windows" {
        let fetch = if qoder {
            "$ErrorActionPreference='Stop'; & ([scriptblock]::Create((Invoke-RestMethod 'https://qoder.com/install.ps1'))) --skip-path"
        } else {
            "$ErrorActionPreference='Stop'; & ([scriptblock]::Create((Invoke-RestMethod 'https://chatgpt.com/codex/install.ps1')))"
        };
        let powershell = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        return install_step(
            &powershell,
            &[
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-Command".into(),
                fetch.into(),
            ],
            work.path(),
            &env,
            "下载安装器或执行安装失败",
            cancel,
        )
        .await;
    }

    let url = if qoder {
        "https://qoder.com/install"
    } else {
        "https://chatgpt.com/codex/install.sh"
    };
    let script = work.path().join("install.sh");
    install_step(
        Path::new("/usr/bin/curl"),
        &[
            "--fail".into(),
            "--silent".into(),
            "--show-error".into(),
            "--location".into(),
            "--proto".into(),
            "=https".into(),
            "--max-filesize".into(),
            "1048576".into(),
            "--output".into(),
            script.as_os_str().to_owned(),
            url.into(),
        ],
        work.path(),
        &[],
        "下载安装器失败，请检查网络后重试",
        cancel,
    )
    .await?;
    let mut args = vec![script.into_os_string()];
    if qoder {
        args.push("--skip-path".into());
    }
    install_step(
        Path::new(if qoder { "/bin/bash" } else { "/bin/sh" }),
        &args,
        work.path(),
        &env,
        "官方安装程序执行失败，请检查系统权限或参考官方安装说明",
        cancel,
    )
    .await
}

async fn install_dsh(
    root: &Path,
    work: &Path,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    let test = [
        "-I".into(),
        "-c".into(),
        "import sys, venv, ensurepip; sys.exit(sys.version_info < (3, 10))".into(),
    ];
    let mut python = None;
    for candidate in executable_candidates(ProviderKind::DeepseekHarness, root) {
        if !candidate.is_file() || candidate.starts_with(root) {
            continue;
        }
        if *cancel.borrow() {
            return Err("已取消安装".into());
        }
        let check = process::capture(
            &candidate,
            &test,
            Some(work),
            b"",
            Duration::from_secs(5),
            65536,
        )
        .await;
        if check.is_ok_and(|output| output.code == Some(0)) {
            python = Some(candidate);
            break;
        }
    }
    let python = python.ok_or("请先安装 Python 3.10 或更高版本，再重试安装 DeepSeek Harness")?;
    let parent = root.parent().ok_or("无法确定 Python 环境目录")?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|_| "无法创建 Python 环境目录")?;
    let created = match tokio::fs::create_dir(root).await {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && root.is_dir() => false,
        Err(_) => return Err("无法创建 Python 环境目录".into()),
    };
    let outcome = async {
        let venv_python = root.join("bin/python3");
        if !venv_python.is_file() {
            install_step(
                &python,
                &[
                    "-I".into(),
                    "-m".into(),
                    "venv".into(),
                    root.as_os_str().to_owned(),
                ],
                work,
                &[],
                "创建独立 Python 环境失败",
                cancel,
            )
            .await?;
        }
        install_step(
            &venv_python,
            &[
                "-I".into(),
                "-m".into(),
                "pip".into(),
                "--isolated".into(),
                "--disable-pip-version-check".into(),
                "--no-input".into(),
                "install".into(),
                "--index-url".into(),
                "https://pypi.org/simple".into(),
                "deepseek-harness-sdk".into(),
            ],
            work,
            &[],
            "安装 DeepSeek Harness SDK 或匹配的运行时失败，请检查网络和 Python 版本",
            cancel,
        )
        .await
    }
    .await;
    if created && outcome.is_err() {
        let _ = tokio::fs::remove_dir_all(root).await;
    }
    outcome
}

async fn install_step(
    binary: &Path,
    args: &[OsString],
    work: &Path,
    env: &[(OsString, OsString)],
    failure: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(), String> {
    if *cancel.borrow() {
        return Err("已取消安装".into());
    }
    let identity = Mutex::new(None);
    let capture = process::capture_observed_with_identity_env(
        binary,
        args,
        Some(work),
        b"",
        Duration::from_secs(601),
        4 * 1024 * 1024,
        env,
        |spawned| {
            *identity.lock().unwrap() = Some(spawned.clone());
            Ok(())
        },
        |_, _| Ok(()),
    );
    tokio::pin!(capture);
    let interruption = tokio::select! {
        result = &mut capture => {
            return match result {
                Ok(output) if output.code == Some(0) => Ok(()),
                Ok(output) => Err(format!("{failure}（退出状态 {}）", output.code.map_or_else(|| "未知".into(), |code| code.to_string()))),
                Err(_) => Err(failure.into()),
            };
        }
        _ = cancel.wait_for(|requested| *requested) => "已取消安装",
        _ = tokio::time::sleep(Duration::from_secs(600)) => "安装超时，请检查网络后重试",
    };
    let child = identity.lock().unwrap().clone();
    if let Some(child) = child {
        #[cfg(unix)]
        let _ = process::cancel_process(&child, Duration::from_millis(150)).await;
        #[cfg(windows)]
        {
            let executable = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join(r"System32\taskkill.exe");
            let _ = process::capture(
                &executable,
                &[
                    "/PID".into(),
                    child.pid.to_string().into(),
                    "/T".into(),
                    "/F".into(),
                ],
                None,
                b"",
                Duration::from_secs(5),
                65536,
            )
            .await;
        }
    }
    Err(interruption.into())
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "downloads the official SDK and runtime from PyPI"]
async fn real_dsh_install_creates_a_detectable_managed_instance() {
    let root = tempfile::tempdir().unwrap();
    let service = AgentService::new(root.path().to_path_buf());
    let (_cancel, mut request) = watch::channel(false);
    install(&service, ProviderKind::DeepseekHarness, &mut request)
        .await
        .unwrap();
    let (instances, found) = service
        .discover_provider(ProviderKind::DeepseekHarness, true, true)
        .await
        .unwrap();
    assert!(found && instances.len() == 1);
    let snapshot = service.snapshot().unwrap();
    let dsh = snapshot
        .instances
        .iter()
        .find(|agent| agent.id == instances[0])
        .unwrap();
    assert_eq!(dsh.installation_source.as_deref(), Some("archmage"));
    assert!(
        dsh.detected_path
            .as_ref()
            .unwrap()
            .starts_with(service.managed_dsh_root())
    );
}
