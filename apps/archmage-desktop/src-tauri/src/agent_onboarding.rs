use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use archmage_core::agent::{AgentManagementSnapshot, AgentService, ProviderKind};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::watch;

type Outcome = Result<AgentManagementSnapshot, String>;

#[derive(Default, Clone)]
pub struct Onboarding {
    active: Arc<Mutex<HashMap<&'static str, Arc<Task>>>>,
}

struct Task {
    install: bool,
    cancel: watch::Sender<bool>,
    outcome: watch::Sender<Option<Outcome>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    provider_kind: ProviderKind,
    stage: &'static str,
}

impl Onboarding {
    pub fn cancel(&self, provider: ProviderKind) {
        if let Some(task) = self.active.lock().unwrap().get(provider.as_str())
            && task.install
        {
            task.cancel.send_replace(true);
        }
    }

    pub async fn run(
        &self,
        app: AppHandle,
        service: AgentService,
        provider: ProviderKind,
        install: bool,
        force: bool,
    ) -> Outcome {
        if !provider.supported() {
            return Err("Agent 类型不受支持".into());
        }
        let key = provider.as_str();
        loop {
            let (task, launch) = {
                let mut active = self.active.lock().unwrap();
                if let Some(task) = active.get(key) {
                    (task.clone(), false)
                } else {
                    let task = Arc::new(Task {
                        install,
                        cancel: watch::channel(false).0,
                        outcome: watch::channel(None).0,
                    });
                    active.insert(key, task.clone());
                    (task, true)
                }
            };

            if launch {
                let active = self.active.clone();
                let task = task.clone();
                let app = app.clone();
                let service = service.clone();
                tauri::async_runtime::spawn(async move {
                    let result = run_provider(
                        &app,
                        &service,
                        provider,
                        install,
                        force,
                        task.cancel.subscribe(),
                    )
                    .await;
                    active.lock().unwrap().remove(key);
                    task.outcome.send_replace(Some(result));
                });
            }

            let mut receiver = task.outcome.subscribe();
            let outcome = receiver
                .wait_for(Option::is_some)
                .await
                .map_err(|_| "Agent 接入任务已结束".to_owned())?
                .clone()
                .expect("observed completed task");
            if !install || task.install {
                return outcome;
            }
        }
    }
}

async fn run_provider(
    app: &AppHandle,
    service: &AgentService,
    provider: ProviderKind,
    install: bool,
    force: bool,
    mut cancel: watch::Receiver<bool>,
) -> Outcome {
    let stage = |stage| {
        let _ = app.emit(
            "agent-onboarding-progress",
            Progress {
                provider_kind: provider,
                stage,
            },
        );
    };
    stage("detecting");
    let (mut verify, present) = service
        .discover_provider(provider, force, false)
        .await
        .map_err(|error| error.to_string())?;
    if install && !present {
        if *cancel.borrow() {
            return Err("已取消安装".into());
        }
        stage("installing");
        let installed = crate::agent_install::install(service, provider, &mut cancel).await;
        stage("detecting");
        let (new, present) = service
            .discover_provider(provider, true, installed.is_ok())
            .await
            .map_err(|error| error.to_string())?;
        // Some upstream installers leave a functional installation when interrupted.
        // A subsequent detection must reuse it without starting another installer.
        installed?;
        if !present {
            return Err("安装程序已结束，但没有找到兼容的 Agent，请检查安装位置".into());
        }
        verify = new;
    }
    if install && *cancel.borrow() {
        return Err("已取消安装".into());
    }
    if !verify.is_empty() {
        stage("verifying");
        for id in verify {
            service
                .verify(&id)
                .await
                .map_err(|error| error.to_string())?;
        }
    }
    service.snapshot().map_err(|error| error.to_string())
}
