mod agent_install;
mod agent_onboarding;

use archmage_core::{
    agent::{AgentInstanceInput, AgentManagementSnapshot, ProviderKind},
    capability::{
        CapabilityConfiguration, CapabilityConfigurationInput, CapabilityManagementSnapshot,
        CustomCapabilityInput, WorkspaceAccess,
    },
    config::Config,
    event::Event,
    provider::codex,
    runtime::{
        ChatAttemptResult, ChatFolder, ChatSubmitResult, ChatSummary, ChatTurnRequest,
        PreparedChatRun, Project, RunRequest, RunSnapshot, RunSummary, Runtime,
    },
    team::{Team, TeamGraph},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager, State};

struct AppState {
    runtime: Runtime,
    onboarding: agent_onboarding::Onboarding,
    active_runs: Arc<Mutex<HashSet<String>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchmageLlmInput {
    endpoint: String,
    model: String,
    api_key: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchmageLlmView {
    endpoint: String,
    model: String,
    has_api_key: bool,
    verified_at: Option<u64>,
}

#[tauri::command]
fn archmage_llm_get(state: State<'_, AppState>) -> Result<Option<ArchmageLlmView>, String> {
    let settings = state.runtime.routing_model_settings();
    let current = settings.current().map_err(|error| error.to_string())?;
    Ok(current.map(|config| ArchmageLlmView {
        has_api_key: settings.validate(&config).is_ok(),
        verified_at: config.verified_at,
        endpoint: config.base_url,
        model: config.model,
    }))
}

#[tauri::command]
fn archmage_llm_save(
    state: State<'_, AppState>,
    input: ArchmageLlmInput,
) -> Result<ArchmageLlmView, String> {
    let config = state
        .runtime
        .routing_model_settings()
        .save_verified(&input.endpoint, &input.model, input.api_key.as_deref())
        .map_err(|error| error.to_string())?;
    Ok(ArchmageLlmView {
        endpoint: config.base_url,
        model: config.model,
        has_api_key: true,
        verified_at: config.verified_at,
    })
}

#[tauri::command]
async fn archmage_llm_test(
    state: State<'_, AppState>,
    input: ArchmageLlmInput,
) -> Result<(), String> {
    state
        .runtime
        .routing_model_settings()
        .test_connection(&input.endpoint, &input.model, input.api_key.as_deref())
        .await
        .map_err(|error| error.to_string())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunEventSignal {
    run_id: String,
    event_sequence: i64,
}

#[tauri::command]
async fn list_agent_install_guidance() -> Vec<agent_install::AgentInstallGuidance> {
    agent_install::list().await
}

#[tauri::command]
async fn onboard_agent(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    provider_kind: ProviderKind,
    install: bool,
    force: bool,
) -> Result<AgentManagementSnapshot, String> {
    state
        .onboarding
        .run(
            app,
            state.runtime.agent_service(),
            provider_kind,
            install,
            force,
        )
        .await
}

#[tauri::command]
fn cancel_agent_onboarding(state: State<'_, AppState>, provider_kind: ProviderKind) {
    state.onboarding.cancel(provider_kind);
}

#[tauri::command]
async fn authenticate_agent(
    state: State<'_, AppState>,
    agent_instance_id: String,
    credential: Option<String>,
) -> Result<AgentManagementSnapshot, String> {
    let service = state.runtime.agent_service();
    match credential {
        Some(value) => service.save_credential(&agent_instance_id, &value),
        None => service.login_native(&agent_instance_id).await,
    }
    .map_err(|error| error.to_string())?;
    service
        .verify(&agent_instance_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn doctor(online: bool) -> Result<serde_json::Value, String> {
    let tools = codex::inspect().await.map_err(|error| error.to_string())?;
    let probe = if online {
        Some(
            codex::readonly_probe(&tools)
                .await
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    Ok(serde_json::json!({
        "tools": tools,
        "authentication": if online { "verified" } else { "not_verified_offline" },
        "probe": probe,
    }))
}

#[tauri::command]
fn get_agent_management(state: State<'_, AppState>) -> Result<AgentManagementSnapshot, String> {
    state
        .runtime
        .agent_management()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn save_agent_instance(
    state: State<'_, AppState>,
    input: AgentInstanceInput,
) -> Result<AgentManagementSnapshot, String> {
    state
        .runtime
        .agent_service()
        .save(&input)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn verify_agent_instance(
    state: State<'_, AppState>,
    agent_instance_id: String,
) -> Result<AgentManagementSnapshot, String> {
    let service = state.runtime.agent_service();
    service
        .verify(&agent_instance_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn discover_agent_instance(
    state: State<'_, AppState>,
    agent_instance_id: String,
) -> Result<AgentManagementSnapshot, String> {
    state
        .runtime
        .agent_service()
        .discover(&agent_instance_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn delete_agent_instance(
    state: State<'_, AppState>,
    agent_instance_id: String,
) -> Result<AgentManagementSnapshot, String> {
    state
        .runtime
        .agent_service()
        .delete(&agent_instance_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn bind_capability(
    state: State<'_, AppState>,
    capability: String,
    agent_instance_id: String,
) -> Result<AgentManagementSnapshot, String> {
    state
        .runtime
        .agent_service()
        .bind(&capability, &agent_instance_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn get_capability_management(
    state: State<'_, AppState>,
) -> Result<CapabilityManagementSnapshot, String> {
    state
        .runtime
        .capability_service()
        .snapshot()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn create_capability(
    state: State<'_, AppState>,
    input: CustomCapabilityInput,
) -> Result<CapabilityConfiguration, String> {
    state
        .runtime
        .capability_service()
        .create(&input)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn save_capability_configuration(
    state: State<'_, AppState>,
    input: CapabilityConfigurationInput,
    workspace_access: Option<WorkspaceAccess>,
) -> Result<CapabilityManagementSnapshot, String> {
    state
        .runtime
        .capability_service()
        .save_with_workspace_access(&input, workspace_access)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_teams(state: State<'_, AppState>) -> Result<Vec<Team>, String> {
    state
        .runtime
        .team_service()
        .list()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn create_team(state: State<'_, AppState>, name: String, graph: TeamGraph) -> Result<Team, String> {
    state
        .runtime
        .team_service()
        .create(&name, &graph)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn save_team(
    state: State<'_, AppState>,
    id: String,
    revision: i64,
    name: String,
    graph: TeamGraph,
) -> Result<Team, String> {
    state
        .runtime
        .team_service()
        .save(&id, revision, &name, &graph)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn start_run(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: RunRequest,
) -> Result<String, String> {
    let run_id = state
        .runtime
        .start_run(&request)
        .await
        .map_err(|error| error.to_string())?;
    queue_run(app, &state, run_id.clone(), None);
    Ok(run_id)
}

#[tauri::command]
fn inspect_chat_folder(state: State<'_, AppState>, folder: PathBuf) -> Result<ChatFolder, String> {
    state
        .runtime
        .inspect_chat_folder(&folder)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn delete_chat(state: State<'_, AppState>, chat_id: String) -> Result<(), String> {
    state
        .runtime
        .delete_chat(&chat_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_chats(state: State<'_, AppState>) -> Result<Vec<ChatSummary>, String> {
    state
        .runtime
        .list_chats()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_projects(state: State<'_, AppState>) -> Result<Vec<Project>, String> {
    state
        .runtime
        .list_projects()
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn create_project(
    state: State<'_, AppState>,
    name: String,
    folder: PathBuf,
) -> Result<Project, String> {
    state
        .runtime
        .create_project(&name, &folder)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn assign_chat_project(
    state: State<'_, AppState>,
    chat_id: String,
    project_id: String,
) -> Result<(), String> {
    state
        .runtime
        .assign_chat_project(&chat_id, &project_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn submit_chat_turn(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: ChatTurnRequest,
) -> Result<ChatSubmitResult, String> {
    let submission = state
        .runtime
        .submit_chat_turn(request)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(prepared) = submission.prepared {
        queue_run(app, &state, prepared.run_id.clone(), Some(prepared));
    }
    Ok(submission.result)
}

#[tauri::command]
fn list_run_attempt_results(
    state: State<'_, AppState>,
    run_id: String,
) -> Result<Vec<ChatAttemptResult>, String> {
    state
        .runtime
        .list_run_attempt_results(&run_id)
        .map_err(|error| error.to_string())
}

fn queue_run(
    app: tauri::AppHandle,
    state: &AppState,
    run_id: String,
    prepared: Option<PreparedChatRun>,
) {
    state.active_runs.lock().unwrap().insert(run_id.clone());
    let runtime = state.runtime.clone();
    let active_runs = state.active_runs.clone();
    let _ = app.emit(
        "run-event",
        RunEventSignal {
            run_id: run_id.clone(),
            event_sequence: 0,
        },
    );
    tauri::async_runtime::spawn(async move {
        if let Some(prepared) = prepared {
            let _ = runtime.run_chat_to_terminal(prepared).await;
        } else {
            let _ = runtime.run_to_terminal(&run_id).await;
        }
        active_runs.lock().unwrap().remove(&run_id);
        let sequence = runtime
            .snapshot(&run_id)
            .map(|snapshot| snapshot.last_event_sequence)
            .unwrap_or_default();
        let _ = app.emit(
            "run-event",
            RunEventSignal {
                run_id,
                event_sequence: sequence,
            },
        );
    });
}

#[tauri::command]
fn list_runs(state: State<'_, AppState>) -> Result<Vec<RunSummary>, String> {
    state.runtime.list_runs().map_err(|error| error.to_string())
}

#[tauri::command]
fn active_run_ids(state: State<'_, AppState>) -> Vec<String> {
    state.active_runs.lock().unwrap().iter().cloned().collect()
}

#[tauri::command]
fn get_run_snapshot(state: State<'_, AppState>, run_id: String) -> Result<RunSnapshot, String> {
    state
        .runtime
        .snapshot(&run_id)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_events(
    state: State<'_, AppState>,
    run_id: String,
    after_sequence: i64,
) -> Result<Vec<Event>, String> {
    state
        .runtime
        .events(&run_id, after_sequence)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn cancel_run(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    state
        .runtime
        .cancel(&run_id)
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn reveal_workspace(state: State<'_, AppState>, run_id: String) -> Result<(), String> {
    let workspace = state
        .runtime
        .snapshot(&run_id)
        .map_err(|error| error.to_string())?
        .workspace
        .ok_or_else(|| "Run workspace is not ready".to_owned())?;
    reveal(&workspace)
}

#[cfg(target_os = "macos")]
fn reveal(path: &std::path::Path) -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err("Finder could not reveal the workspace".into())
    }
}

#[cfg(not(target_os = "macos"))]
fn reveal(_path: &std::path::Path) -> Result<(), String> {
    Err("Reveal workspace is currently implemented for macOS".into())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let root = std::env::var_os("ARCHMAGE_HOME").map(PathBuf::from);
            let runtime = Runtime::open(Config::resolve(root.as_deref(), None)?)?;
            runtime.reconcile_interrupted()?;
            let recovered = runtime.recover_chat_runs()?;
            let state = AppState {
                runtime,
                onboarding: agent_onboarding::Onboarding::default(),
                active_runs: Arc::new(Mutex::new(HashSet::new())),
            };
            for prepared in recovered {
                queue_run(
                    app.handle().clone(),
                    &state,
                    prepared.run_id.clone(),
                    Some(prepared),
                );
            }
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            doctor,
            archmage_llm_get,
            archmage_llm_save,
            archmage_llm_test,
            list_agent_install_guidance,
            onboard_agent,
            cancel_agent_onboarding,
            authenticate_agent,
            get_agent_management,
            save_agent_instance,
            discover_agent_instance,
            verify_agent_instance,
            delete_agent_instance,
            bind_capability,
            get_capability_management,
            create_capability,
            save_capability_configuration,
            list_teams,
            create_team,
            save_team,
            start_run,
            inspect_chat_folder,
            list_chats,
            delete_chat,
            list_projects,
            create_project,
            assign_chat_project,
            submit_chat_turn,
            list_run_attempt_results,
            list_runs,
            active_run_ids,
            get_run_snapshot,
            list_events,
            cancel_run,
            reveal_workspace,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Archmage desktop");
}
