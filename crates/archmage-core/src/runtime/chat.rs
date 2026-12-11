use super::{FrozenRunDefinition, RunRequest, RunSnapshot, Runtime, control::RunOwnerLock};
use crate::{
    artifact::ArtifactStore,
    error::{Error, Result},
    event::Event,
    process::{cancel_process_blocking, identity_is_alive},
    store::{
        Store,
        chat::{ChatAdmission, ChatAttemptResult, ChatRecord, ChatSummary},
    },
    workspace::{self, ExecutionWorkspace, directory_identity},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatFolder {
    pub folder: PathBuf,
    pub workspace_kind: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnRequest {
    pub request_id: String,
    pub chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub folder: Option<PathBuf>,
    pub goal: String,
    pub team_id: String,
    pub target_branch: Option<String>,
    pub parent_run_id: Option<String>,
    pub confirmation: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ChatSubmitResult {
    Accepted {
        chat_id: String,
        run_id: String,
    },
    ConfirmationRequired {
        confirmation: String,
        reason: String,
    },
}

pub struct ChatSubmission {
    pub result: ChatSubmitResult,
    pub prepared: Option<PreparedChatRun>,
}

pub struct PreparedChatRun {
    pub run_id: String,
    pub(super) owner: RunOwnerLock,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Continuation {
    run_id: String,
    goal: String,
    state: String,
    outcome: Option<String>,
    team: Option<PreviousTeam>,
    workspace_snapshot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clarification: Option<String>,
    results: Vec<PreviousResult>,
}

#[derive(Serialize, Deserialize)]
struct PreviousTeam {
    id: String,
    name: String,
    revision: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviousResult {
    capability: String,
    attempt_id: String,
    result: ArtifactReference,
    changeset: Option<ArtifactReference>,
}

#[derive(Serialize, Deserialize)]
struct ArtifactReference {
    id: String,
    sha256: String,
}

impl Runtime {
    pub fn inspect_chat_folder(&self, folder: &Path) -> Result<ChatFolder> {
        let selection = workspace::inspect_selection(folder)?;
        let workspace_kind = if selection.git.is_some() {
            "git_worktree"
        } else {
            let data = fs::canonicalize(&self.config.data_root)?;
            if data.starts_with(&selection.source) || selection.source.starts_with(&data) {
                return Err(Error::Preflight(
                    "the selected folder overlaps Archmage's data directory".into(),
                ));
            }
            "folder"
        };
        Ok(ChatFolder {
            folder: selection.source,
            workspace_kind: workspace_kind.into(),
        })
    }

    pub fn delete_chat(&self, chat: &str) -> Result<()> {
        self.store()?.delete_chat(chat)
    }

    pub fn list_chats(&self) -> Result<Vec<ChatSummary>> {
        self.store()?.list_chats()
    }

    pub fn list_run_attempt_results(&self, run: &str) -> Result<Vec<ChatAttemptResult>> {
        let store = self.store()?;
        let mut results = store.run_attempt_results(run)?;
        if store
            .chat_for_run(run)?
            .is_some_and(|chat| chat.workspace_kind == "folder")
        {
            let artifacts = ArtifactStore::open(&self.config.data_root.join("artifacts"))?;
            for result in &mut results {
                let Some(id) = &result.changeset_artifact_id else {
                    continue;
                };
                let Ok(artifact) = artifacts.read_committed(&store, id) else {
                    continue;
                };
                let Ok(changeset) = serde_json::from_slice::<Value>(&artifact) else {
                    continue;
                };
                if changeset["kind"] == "folder" {
                    result.file_changes = serde_json::from_value(changeset["changes"].clone()).ok();
                }
            }
        }
        Ok(results)
    }

    pub async fn submit_chat_turn(&self, mut input: ChatTurnRequest) -> Result<ChatSubmission> {
        let submit_id = Uuid::parse_str(&input.request_id)
            .map_err(|_| Error::Preflight("invalid submission ID".into()))?;
        input.request_id = submit_id.to_string();
        let confirmation = input.confirmation.take();
        let request_hash = digest(&json!(input));
        if let Some((chat, run)) = self
            .store()?
            .chat_request(&input.request_id, &request_hash)?
        {
            return Ok(accepted(chat, run, None));
        }
        if input.chat_id.is_some()
            && (input.folder.is_some()
                || input.target_branch.is_some()
                || input.project_id.is_some())
        {
            return Err(Error::Preflight(
                "choose a new chat to change the project, working folder or branch".into(),
            ));
        }
        if input.project_id.is_some() && input.folder.is_some() {
            return Err(Error::Preflight(
                "project chats use the project folder".into(),
            ));
        }
        let project = input
            .project_id
            .as_deref()
            .map(|id| self.store()?.project(id))
            .transpose()?;
        let selected = match &input.chat_id {
            Some(chat_id) => {
                let chat = self.store()?.chat(chat_id)?;
                ChatFolder {
                    folder: chat.folder.into(),
                    workspace_kind: chat.workspace_kind,
                }
            }
            None => match &project {
                Some(project) => self.inspect_project_folder(project)?,
                None => self.inspect_chat_folder(input.folder.as_deref().ok_or_else(|| {
                    Error::Preflight("choose a folder before sending the first task".into())
                })?)?,
            },
        };
        let folder = selected.folder;
        let mut request = RunRequest::new(&folder, input.goal.clone())?.with_team(&input.team_id);
        request.target_branch = input.target_branch.clone();
        let mut team = self.resolve_team(&request)?;
        if team.graph.mode != crate::team::TeamMode::Routed
            && self
                .routing_model_settings()
                .current()
                .map_err(|error| Error::Preflight(error.to_string()))?
                .is_some()
        {
            // A configured Archmage model routes new chat turns using the Team's roster.
            team.graph.mode = crate::team::TeamMode::Routed;
            team.graph.edges.clear();
            team.graph.entry = None;
            team.graph.terminal = None;
        }
        let (mut bindings, configurations) = self.frozen_capability_settings(&team.graph)?;
        self.preflight_agent_bindings(&mut bindings, selected.workspace_kind == "folder")
            .await?;
        let definition =
            self.frozen_run_definition(&request, folder.clone(), bindings, configurations, team)?;
        let frozen_team = definition.team.as_ref().ok_or(Error::Conflict)?;
        let encoded = serde_json::to_value(&definition).map_err(json_error)?;
        let nodes = definition
            .nodes
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();

        let admission =
            RunOwnerLock::acquire(&self.config.data_root.join("locks"), "chat-admission")?;
        let mut store = self.store()?;
        if let Some((chat, run)) = store.chat_request(&input.request_id, &request_hash)? {
            return Ok(accepted(chat, run, None));
        }
        let run_id = Uuid::new_v4().to_string();
        let (chat, start_id, continuation) = if let Some(chat_id) = &input.chat_id {
            let chat = store.chat(chat_id)?;
            let head = store.chat_head(chat_id)?;
            if input.parent_run_id.as_deref() != Some(&head.run_id) {
                return Err(Error::Preflight(
                    "a newer task exists in this chat; reload before sending".into(),
                ));
            }
            if !head.released {
                return Err(Error::Preflight(
                    "the previous task has not released its workspace".into(),
                ));
            }
            store.ensure_workspace_idle(&chat.workspace_path)?;
            let before = self.chat_workspace_snapshot(&store, &head.run_id)?;
            let start = snapshot_id(&before)?.to_owned();
            let can_continue =
                head.state == "completed" || store.chat_clarification(&head.run_id)?.is_some();
            let needs_confirmation =
                !can_continue || head.end_snapshot_id.as_deref() != Some(&start);
            if needs_confirmation {
                let token = digest(&json!([&request_hash, &head.run_id, &head.state, &start]));
                if confirmation.as_deref() != Some(&token) {
                    let reason = if !can_continue {
                        "上一轮未正常完成。是否基于当前文件继续？"
                    } else {
                        "工作区与上一轮结束时的记录不同。是否基于当前文件继续？"
                    };
                    return Ok(ChatSubmission {
                        result: ChatSubmitResult::ConfirmationRequired {
                            confirmation: token,
                            reason: reason.into(),
                        },
                        prepared: None,
                    });
                }
            }
            let continuation = self.freeze_continuation(&store, &head.run_id, &start)?;
            (chat, Some(start), Some(continuation))
        } else {
            if input.parent_run_id.is_some() {
                return Err(Error::Preflight(
                    "a new chat cannot specify a previous run".into(),
                ));
            }
            let rechecked = match &project {
                Some(project) => self.inspect_project_folder(project)?,
                None => self.inspect_chat_folder(&folder)?,
            };
            if rechecked.folder != folder || rechecked.workspace_kind != selected.workspace_kind {
                return Err(Error::Workspace(
                    "selected folder changed during preflight".into(),
                ));
            }
            let source_identity = match project {
                Some(project) => project.source_identity,
                None => directory_identity(&folder)?,
            };
            let is_git = selected.workspace_kind == "git_worktree";
            let workspace_path = if is_git {
                fs::canonicalize(self.chat_worktrees()?)?.join(&run_id)
            } else {
                if definition.target_branch.is_some() {
                    return Err(Error::Preflight(
                        "branch selection requires a committed Git repository root".into(),
                    ));
                }
                folder.clone()
            };
            let chat = ChatRecord {
                id: Uuid::new_v4().to_string(),
                project_id: input.project_id,
                title: input.goal.trim().chars().take(76).collect(),
                folder: path_text(&folder)?.into(),
                workspace_kind: selected.workspace_kind,
                workspace_path: path_text(&workspace_path)?.into(),
                workspace_run_id: run_id.clone(),
                source_identity,
                workspace_identity: None,
                branch: None,
            };
            (chat, None, None)
        };
        let owner = self.lock_run(&run_id)?;
        store.admit_chat_turn(ChatAdmission {
            chat: &chat,
            parent_run_id: input.parent_run_id.as_deref(),
            run_id: &run_id,
            request_id: &input.request_id,
            request_hash: &request_hash,
            goal: &input.goal,
            team_id: &frozen_team.id,
            team_name: &frozen_team.name,
            nodes: &nodes,
            definition: &encoded,
            start_snapshot_id: start_id.as_deref(),
            continuation: continuation.as_ref(),
        })?;
        drop(admission);

        let prepared = match self.prepare_chat_run(&mut store, &chat, &run_id, &definition) {
            Ok(()) => Some(PreparedChatRun {
                run_id: run_id.clone(),
                owner,
            }),
            Err(error) => {
                store.end_chat_run(&run_id, None, Some(&error.to_string()))?;
                None
            }
        };
        Ok(accepted(chat.id, run_id, prepared))
    }

    fn chat_worktrees(&self) -> Result<PathBuf> {
        let path = self.config.data_root.join("worktrees");
        fs::create_dir_all(&path)?;
        if fs::symlink_metadata(&path)?.file_type().is_symlink() {
            return Err(Error::Workspace(
                "worktree directory cannot be a symlink".into(),
            ));
        }
        Ok(path)
    }

    fn prepare_chat_run(
        &self,
        store: &mut Store,
        chat: &ChatRecord,
        run: &str,
        definition: &FrozenRunDefinition,
    ) -> Result<()> {
        let identity;
        let branch;
        let execution;
        if chat.workspace_run_id != run || chat.workspace_identity.is_some() {
            let record = store.workspace_for_run(run)?;
            execution = ExecutionWorkspace::open(&record)?;
            identity = record
                .directory_identity
                .ok_or_else(|| Error::Workspace("workspace identity is missing".into()))?;
            branch = chat.branch.clone();
        } else if chat.workspace_kind == "folder" {
            let folder = Path::new(&chat.folder);
            if fs::canonicalize(folder)? != folder
                || directory_identity(folder)? != chat.source_identity
            {
                return Err(Error::Workspace(
                    "selected folder was moved or replaced".into(),
                ));
            }
            let mut ready = chat.clone();
            ready.workspace_identity = Some(chat.source_identity.clone());
            execution = ExecutionWorkspace::open(&ready.folder_workspace()?)?;
            identity = ready.workspace_identity.ok_or(Error::Conflict)?;
            branch = None;
        } else {
            let source = Path::new(&chat.folder);
            if fs::canonicalize(source)? != source
                || directory_identity(source)? != chat.source_identity
            {
                return Err(Error::Workspace(
                    "source repository was moved or replaced".into(),
                ));
            }
            match store.run(run)?.state.as_str() {
                "created" => {
                    workspace::provision(
                        store,
                        run,
                        source,
                        &self.chat_worktrees()?,
                        definition.target_branch.as_deref(),
                    )?;
                }
                "provisioning" => {
                    workspace::reconcile(store, run)?;
                }
                "running" => {}
                _ => return Err(Error::Conflict),
            }
            let mut record = store.owned_workspace(run)?;
            if record.path != chat.workspace_path {
                return Err(Error::Workspace(
                    "worktree path does not match the registered path".into(),
                ));
            }
            identity = directory_identity(Path::new(&record.path))?;
            branch = record.branch_name().map(str::to_owned);
            record.directory_identity = Some(identity.clone());
            execution = ExecutionWorkspace::open(&record)?;
        }
        let before = execution.snapshot()?;
        let before = snapshot_id(&before)?;
        if let Some(frozen) = store.chat_continuation(run)?
            && frozen["workspaceSnapshotId"].as_str() != Some(before)
        {
            return Err(Error::Workspace(
                "workspace changed after the task was submitted".into(),
            ));
        }
        store.ready_chat_workspace(&chat.id, run, &identity, branch.as_deref(), before)
    }

    fn chat_workspace_snapshot(&self, store: &Store, run: &str) -> Result<Value> {
        let record = store.workspace_for_run(run).map_err(|error| {
            Error::Workspace(format!("the chat workspace is unavailable: {error}"))
        })?;
        if record.directory_identity.is_none() || record.state != "ready" {
            return Err(Error::Workspace(
                "the chat workspace was not prepared".into(),
            ));
        }
        ExecutionWorkspace::open(&record)?.snapshot()
    }

    fn freeze_continuation(&self, store: &Store, parent: &str, start: &str) -> Result<Value> {
        let previous = store.run_definition(parent)?;
        let definition: FrozenRunDefinition =
            serde_json::from_value(previous.definition).map_err(json_error)?;
        let latest: BTreeMap<_, _> = store
            .run_attempt_results(parent)?
            .into_iter()
            .map(|result| (result.capability.clone(), result))
            .collect();
        let artifacts = ArtifactStore::open(&self.config.data_root.join("artifacts"))?;
        let results = latest
            .into_values()
            .map(|item| {
                let result = verified_artifact(
                    store,
                    &artifacts,
                    &item.result_artifact_id,
                    &item.attempt_id,
                )?;
                let changeset = item
                    .changeset_artifact_id
                    .as_ref()
                    .map(|id| verified_artifact(store, &artifacts, id, &item.attempt_id))
                    .transpose()?;
                Ok(PreviousResult {
                    capability: item.capability,
                    attempt_id: item.attempt_id,
                    result,
                    changeset,
                })
            })
            .collect::<Result<_>>()?;
        serde_json::to_value(Continuation {
            run_id: previous.id,
            goal: previous.goal,
            state: previous.state,
            outcome: previous.outcome,
            team: definition.team.map(|team| PreviousTeam {
                id: team.id,
                name: team.name,
                revision: team.revision,
            }),
            workspace_snapshot_id: start.into(),
            clarification: store.chat_clarification(parent)?,
            results,
        })
        .map_err(json_error)
    }

    async fn answer_chat_turn(&self, run_id: &str) -> Result<()> {
        let run = self.snapshot(run_id)?;
        if !matches!(run.state.as_str(), "completed" | "blocked" | "failed") {
            return Ok(());
        }
        let store = self.store()?;
        let events = store.events(run_id, 0)?;
        if events
            .iter()
            .any(|event| event.event_type == "archmage.final")
        {
            return Ok(());
        }
        if run.state == "failed" {
            let message = describe_run(&run, &events);
            return self.store()?.record_archmage_final(run_id, &message);
        }
        let decisive = events
            .iter()
            .rev()
            .find(|event| event.event_type == "routing.decided");
        let evidence =
            decisive.and_then(|event| event.payload["decision"]["artifact_ids"].as_array());
        let blocker = decisive.and_then(|event| {
            (event.payload["decision"]["action"] == "blocked")
                .then(|| event.payload["decision"]["reason"].as_str())
                .flatten()
        });
        let mut deliveries = store.run_attempt_results(run_id)?;
        drop(store);
        let completion_order: std::collections::HashMap<_, _> = events
            .iter()
            .filter(|event| matches!(event.event_type.as_str(), "node.succeeded" | "node.blocked"))
            .filter_map(|event| event.attempt_id.as_deref().map(|id| (id, event.sequence)))
            .collect();
        deliveries.sort_by_key(|item| {
            let selected = evidence.is_some_and(|ids| {
                ids.iter()
                    .any(|id| id.as_str() == Some(item.result_artifact_id.as_str()))
            });
            std::cmp::Reverse((
                selected,
                completion_order
                    .get(item.attempt_id.as_str())
                    .copied()
                    .unwrap_or_default(),
            ))
        });
        let deliveries: Vec<_> = deliveries
            .iter()
            .take(8)
            .map(|result| {
                let (status, summary) = super::routing::summarize_delivery(&result.output);
                let capability = run
                    .capability_configurations
                    .get(&result.capability)
                    .map_or(result.capability.as_str(), |item| {
                        item.display_name.as_str()
                    });
                let details: String = ["details_markdown", "design_markdown"]
                    .iter()
                    .filter_map(|field| result.output[field].as_str())
                    .flat_map(str::chars)
                    .take(650)
                    .collect();
                json!({"capability":capability,"status":status,"summary":summary,"details":details})
            })
            .collect();
        let settings = self.routing_model_settings();
        let model = run
            .routing_model
            .clone()
            .or_else(|| settings.current().ok().flatten());
        let input = json!({
            "task":run.goal.chars().take(3000).collect::<String>(), "state":run.state,
            "outcome":run.outcome, "blocker":blocker, "verified_deliveries":deliveries
        });
        let generated = match model {
            Some(model) => settings.summarize_final(&model, &input).await.ok(),
            None => None,
        };
        let message = generated.unwrap_or_else(|| {
            let latest = deliveries
                .first()
                .and_then(|item| item["summary"].as_str())
                .filter(|summary| {
                    !summary.trim().is_empty() && !summary.trim_start().starts_with(['{', '[', '`'])
                });
            match (run.state.as_str(), run.outcome.as_deref()) {
                ("completed", Some("changes_requested")) => latest
                    .map(|summary| format!("仍有事项需要处理。\n\n{summary}"))
                    .unwrap_or_else(|| "本轮结束，有事项需要继续处理。".into()),
                ("completed", _) => latest
                    .unwrap_or("本轮已完成，执行详情中可查看交付。")
                    .into(),
                ("blocked", _) => blocker
                    .map(|reason| format!("本轮遇到阻塞。{reason}"))
                    .unwrap_or_else(|| "本轮遇到阻塞，执行详情中可查看已交付的结果。".into()),
                _ => "本轮未能完成。可以在运行详情中查看原因和已有结果。".into(),
            }
        });
        self.store()?.record_archmage_final(run_id, &message)
    }

    pub(super) fn chat_continuation(
        &self,
        run: &str,
        store: &Store,
        artifacts: &ArtifactStore,
    ) -> Result<Option<Value>> {
        let Some(frozen) = store.chat_continuation(run)? else {
            return Ok(None);
        };
        let continuation: Continuation = serde_json::from_value(frozen).map_err(json_error)?;
        let results = continuation
            .results
            .iter()
            .map(|item| {
                if store.run_id_for_attempt(&item.attempt_id)? != continuation.run_id {
                    return Err(Error::Conflict);
                }
                let result =
                    read_frozen_artifact(store, artifacts, &item.result, &item.attempt_id)?;
                let decoded: Value = serde_json::from_slice(&result).map_err(json_error)?;
                let summary = decoded.get("deliverable").unwrap_or(&decoded)["summary_markdown"]
                    .as_str()
                    .map(|summary| bounded_excerpt(summary.as_bytes(), 1200));
                let changeset = item
                    .changeset
                    .as_ref()
                    .map(|reference| {
                        let content =
                            read_frozen_artifact(store, artifacts, reference, &item.attempt_id)?;
                        Ok::<_, Error>(bounded_excerpt(&content, 1200))
                    })
                    .transpose()?;
                Ok(json!({
                    "capability":item.capability, "attemptId":item.attempt_id,
                    "result":item.result, "summary":summary, "resultExcerpt":bounded_excerpt(&result, 3200),
                    "changeset":item.changeset,"changesetExcerpt":changeset,
                }))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(json!({
            "runId":continuation.run_id, "goal":continuation.goal.chars().take(4000).collect::<String>(),
            "state":continuation.state, "outcome":continuation.outcome, "team":continuation.team,
            "workspaceSnapshotId":continuation.workspace_snapshot_id, "results":results, "clarification":continuation.clarification,
        })))
    }

    pub(super) fn lock_run(&self, run: &str) -> Result<RunOwnerLock> {
        RunOwnerLock::acquire(&self.config.data_root.join("locks"), run)
    }

    pub async fn run_chat_to_terminal(
        &self,
        prepared: PreparedChatRun,
    ) -> Result<super::RunSnapshot> {
        let PreparedChatRun {
            run_id,
            owner: _owner,
        } = prepared;
        let current = self.snapshot(&run_id)?;
        let result = if matches!(current.state.as_str(), "completed" | "blocked" | "failed") {
            Ok(current)
        } else {
            self.run_to_terminal_inner(&run_id).await
        };
        let mut store = self.store()?;
        let close = self.provider_pool.close_run(&run_id).await;
        if let Err(error) = &close {
            store.chat_recovery_error(&run_id, &error.to_string())?;
        }
        for process in store.chat_processes(&run_id)? {
            if identity_is_alive(&process)
                && let Err(error) =
                    crate::process::cancel_process(&process, Duration::from_secs(5)).await
            {
                store.chat_recovery_error(&run_id, &error.to_string())?;
                return Err(error);
            }
        }
        store.apply_chat_cancel(&run_id)?;
        let failure = if matches!(
            store.run(&run_id)?.state.as_str(),
            "created" | "provisioning" | "running"
        ) {
            Some(result.as_ref().err().map_or_else(
                || "run stopped before reaching a terminal state".into(),
                ToString::to_string,
            ))
        } else {
            None
        };
        drop(store);
        let answer = if failure.is_none() {
            self.answer_chat_turn(&run_id).await
        } else {
            Ok(())
        };
        self.finish_chat_execution(&run_id, failure.as_deref())?;
        answer?;
        result.and_then(|_| close.and_then(|()| self.snapshot(&run_id)))
    }

    pub(super) fn finish_chat_execution(&self, run: &str, failure: Option<&str>) -> Result<()> {
        let mut store = self.store()?;
        if store.chat_for_run(run)?.is_none() {
            return Ok(());
        }
        let snapshot = self.chat_workspace_snapshot(&store, run);
        match snapshot {
            Ok(snapshot) => store.end_chat_run(run, Some(snapshot_id(&snapshot)?), failure),
            Err(error) => {
                store.end_chat_run(run, None, Some(failure.unwrap_or(&error.to_string())))
            }
        }
    }

    pub fn recover_chat_runs(&self) -> Result<Vec<PreparedChatRun>> {
        let mut store = self.store()?;
        let mut restart = Vec::new();
        for run in store.unfinished_chat_turns()? {
            let owner = match self.lock_run(&run) {
                Ok(owner) => owner,
                Err(Error::Conflict) => continue,
                Err(error) => return Err(error),
            };
            match self.recover_chat_run(&mut store, &run) {
                Ok(true) => restart.push(PreparedChatRun { run_id: run, owner }),
                Ok(false) => {}
                Err(error) => store.chat_recovery_error(&run, &error.to_string())?,
            }
        }
        Ok(restart)
    }

    fn recover_chat_run(&self, store: &mut Store, run: &str) -> Result<bool> {
        let record = store.run_definition(run)?;
        let unstarted = matches!(record.state.as_str(), "created" | "provisioning")
            || (record.state == "running"
                && !store
                    .events(run, 0)?
                    .iter()
                    .any(|event| event.event_type == "owner.claimed"));
        if unstarted {
            let chat = store.chat_for_run(run)?.ok_or(Error::Conflict)?;
            let definition = serde_json::from_value(record.definition).map_err(json_error)?;
            return match self.prepare_chat_run(store, &chat, run, &definition) {
                Ok(()) => Ok(true),
                Err(error) => {
                    store.end_chat_run(run, None, Some(&error.to_string()))?;
                    Ok(false)
                }
            };
        }
        for process in store.chat_processes(run)? {
            if identity_is_alive(&process) {
                cancel_process_blocking(&process, Duration::from_secs(5))?;
            }
        }
        store.apply_chat_cancel(run)?;
        if matches!(record.state.as_str(), "completed" | "blocked" | "failed") {
            return Ok(true);
        }
        if store.run(run)?.state == "running" && self.snapshot(run)?.routing_model.is_some() {
            store.requeue_unstarted_routing_delivery(run)?;
            if store.routing_can_resume(run)? {
                return match self.chat_workspace_snapshot(store, run) {
                    Ok(_) => Ok(true),
                    Err(error) => {
                        store.chat_recovery_error(run, &error.to_string())?;
                        store.interrupt_orphaned_run(run)?;
                        store.end_chat_run(run, None, Some(&error.to_string()))?;
                        Ok(false)
                    }
                };
            }
        }
        store.interrupt_orphaned_run(run)?;
        self.finish_chat_execution(run, None)?;
        Ok(false)
    }
}

/// Describe scheduler facts without inferring failure causes from Agent reports.
pub(super) fn describe_run(run: &RunSnapshot, events: &[Event]) -> String {
    let status = match run.state.as_str() {
        "failed" => "运行失败。",
        "blocked" => "运行已阻塞。",
        "completed" => "运行已结束。",
        "cancelled" => "运行已取消。",
        "interrupted" => "运行已中断。",
        _ => "运行尚未结束。",
    };
    let mut message = status.to_owned();
    if let Some(delivery) = run.flow_deliveries.last() {
        let target = run
            .capability_configurations
            .get(&delivery.target)
            .map_or(delivery.target.as_str(), |capability| {
                capability.display_name.as_str()
            });
        let started = delivery.attempt_id.as_ref().is_some_and(|attempt| {
            events.iter().any(|event| {
                event.event_type == "node.started" && event.attempt_id.as_ref() == Some(attempt)
            })
        });
        message.push_str(&format!("第 {} 步已分派给 {target}。", delivery.sequence));
        if started {
            message.push_str("该次执行已启动。");
        }
        if delivery.state == "completed" {
            message.push_str("该次执行已交付结果。");
        }
    } else if events
        .iter()
        .any(|event| event.event_type == "routing.started")
    {
        message.push_str("首轮路由结束时尚未分派 Agent。");
    }

    if let Some(failure) = events.iter().rev().find(|event| {
        matches!(
            event.event_type.as_str(),
            "workflow.failed" | "workflow.blocked"
        )
    }) {
        if let Some(reason) = failure.payload["reason"]
            .as_str()
            .or_else(|| failure.payload["error_code"].as_str())
        {
            message.push_str(&format!("原因：{reason}"));
        }
    }
    message
}

fn accepted(chat_id: String, run_id: String, prepared: Option<PreparedChatRun>) -> ChatSubmission {
    ChatSubmission {
        result: ChatSubmitResult::Accepted { chat_id, run_id },
        prepared,
    }
}

fn snapshot_id(value: &Value) -> Result<&str> {
    value["id"]
        .as_str()
        .ok_or_else(|| Error::Workspace("workspace snapshot has no ID".into()))
}

pub(super) fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::Preflight("workspace path must be UTF-8".into()))
}

fn digest(value: &Value) -> String {
    format!("{:x}", Sha256::digest(value.to_string()))
}

fn json_error(error: serde_json::Error) -> Error {
    Error::Preflight(error.to_string())
}

fn verified_artifact(
    store: &Store,
    artifacts: &ArtifactStore,
    id: &str,
    attempt: &str,
) -> Result<ArtifactReference> {
    let artifact = artifacts.read_committed_info(store, id).map_err(|error| {
        Error::Preflight(format!("cannot read prior result artifact {id}: {error}"))
    })?;
    if artifact.producer_attempt_id != attempt {
        return Err(Error::Conflict);
    }
    Ok(ArtifactReference {
        id: id.into(),
        sha256: artifact.sha256,
    })
}

fn read_frozen_artifact(
    store: &Store,
    artifacts: &ArtifactStore,
    reference: &ArtifactReference,
    attempt: &str,
) -> Result<Vec<u8>> {
    let artifact = artifacts.read_committed_info(store, &reference.id)?;
    if artifact.producer_attempt_id != attempt || artifact.sha256 != reference.sha256 {
        return Err(Error::Conflict);
    }
    Ok(artifact.bytes)
}

fn bounded_excerpt(bytes: &[u8], max_chars: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut characters = text.chars();
    let mut excerpt = characters.by_ref().take(max_chars).collect::<String>();
    if characters.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}
