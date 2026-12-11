use super::{RunSnapshot, Runtime};
use crate::{
    artifact::ArtifactStore,
    capability::WorkspaceAccess,
    error::{Error, Result},
    routing::{
        RoutingConfigRef, RoutingConfigStore, RoutingDecision, RoutingDelivery, RoutingError,
        RoutingFact, RoutingInput, RoutingMember,
    },
    store::{WorkspaceRecord, routing::RoutingArtifact},
    team::TeamMode,
    workspace::ExecutionWorkspace,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

#[cfg(all(test, unix))]
mod tests;

impl Runtime {
    pub fn routing_model_settings(&self) -> &RoutingConfigStore {
        &self.routing_settings
    }

    pub(super) fn freeze_routing_model(&self, mode: TeamMode) -> Result<Option<RoutingConfigRef>> {
        if mode != TeamMode::Routed {
            return Ok(None);
        }
        let settings = self.routing_model_settings();
        let model = settings.current()?.ok_or_else(|| {
            Error::Preflight(
                "Configure the Archmage routing model in Settings before sending this task".into(),
            )
        })?;
        settings.validate(&model)?;
        Ok(Some(model))
    }

    pub(super) async fn run_routed_to_terminal(
        &self,
        run_id: &str,
        generation: i64,
    ) -> Result<RunSnapshot> {
        let result = self.run_routing_loop(run_id, generation).await;
        if let Err(error) = &result {
            let mut store = self.store()?;
            store.apply_chat_cancel(run_id)?;
            let reason = matches!(error, Error::Routing(_)).then(|| error.to_string());
            let _ = store.fail_flow_run_with_reason(
                run_id,
                generation,
                super::dispatch::error_code(error),
                reason,
            );
        }
        result
    }

    async fn run_routing_loop(&self, run_id: &str, generation: i64) -> Result<RunSnapshot> {
        loop {
            let run = self.snapshot(run_id)?;
            match run.state.as_str() {
                "completed" | "blocked" | "cancelled" => return Ok(run),
                "running" => {}
                _ => return Err(Error::Conflict),
            }
            let mut store = self.store()?;
            if let Some(delivery) = store.claim_flow_delivery(run_id, generation)? {
                drop(store);
                self.dispatch_flow_delivery(&run, &delivery, generation)
                    .await?;
            } else {
                drop(store);
                self.route_delivery(&run, generation).await?;
            }
        }
    }

    async fn route_delivery(&self, run: &RunSnapshot, generation: i64) -> Result<()> {
        let model = run.routing_model.as_ref().ok_or(Error::Conflict)?;
        let sequence = i64::try_from(run.flow_deliveries.len()).map_err(|_| Error::Conflict)? + 1;
        let mut store = self.store()?;
        let chat_record = store.chat_for_run(&run.id)?;
        let chat = chat_record.is_some();
        store.begin_routing(&run.id, generation, sequence)?;
        let artifacts = ArtifactStore::open(&self.config.data_root.join("artifacts"))?;
        let records = store.routing_artifacts(&run.id)?;
        let previous = self.chat_continuation(&run.id, &store, &artifacts)?;
        let mut runtime_facts = BTreeMap::new();
        let workspace = chat_record
            .as_ref()
            .map(|_| store.workspace_for_run(&run.id))
            .transpose()?;
        if let Some(workspace) = workspace.as_ref().filter(|record| record.state == "ready") {
            let kind = if workspace.kind == "git_worktree" {
                "Git worktree"
            } else {
                "folder"
            };
            runtime_facts.insert(
                RoutingFact::Workspace,
                format!(
                    "The current chat has an attached {kind}. A dispatched member can inspect it."
                ),
            );
        }
        if let Some(parent) = previous.as_ref().and_then(|value| value["runId"].as_str())
            && let Some(parent_chat) = store.chat_for_run(parent)?
            && chat_record
                .as_ref()
                .is_some_and(|chat| chat.id == parent_chat.id)
        {
            let parent_run = self.snapshot(parent)?;
            let parent_events = store.events(parent, 0)?;
            runtime_facts.insert(
                RoutingFact::PreviousRun,
                super::chat::describe_run(&parent_run, &parent_events),
            );
        }
        drop(store);

        let input = RoutingInput {
            task: run.goal.clone(),
            members: run
                .capability_configurations
                .values()
                .map(|member| RoutingMember {
                    capability_id: member.key.clone(),
                    description: match member.workspace_access {
                        Some(access) => {
                            let access = match access {
                                WorkspaceAccess::ReadOnly => "read-only",
                                WorkspaceAccess::WorkspaceWrite => "workspace write",
                            };
                            format!(
                                "{} — {}. Workspace access: {access}.",
                                member.display_name, member.description
                            )
                        }
                        None => format!("{} — {}", member.display_name, member.description),
                    },
                })
                .collect(),
            previous_result: previous.as_ref().map(summarize_previous),
            runtime_facts,
            deliveries: records
                .iter()
                .take(12)
                .map(|record| {
                    let (status, summary) = summarize_delivery(&record.output);
                    RoutingDelivery {
                        artifact_id: record.id.clone(),
                        capability_id: record.capability.clone(),
                        status,
                        summary,
                    }
                })
                .collect(),
        };
        let input = input.bounded_for_request()?;
        let settings = self.routing_model_settings();
        let mut retried = false;
        let mut decision = loop {
            let decision = if chat {
                settings.decide_chat(model, &input).await
            } else {
                settings.decide(model, &input).await
            };
            match decision {
                Ok(decision)
                    if decision_matches_channel(chat, &decision)
                        && validate_decision(&input, &decision) =>
                {
                    break decision;
                }
                Ok(_) if !retried => {}
                Ok(_) => return Err(RoutingError::InvalidEvidence.into()),
                Err(error) if !retried && error.is_retryable() => {}
                Err(error) => return Err(error.into()),
            }
            retried = true;
        };
        if let RoutingDecision::AnswerFromRuntime { fact, reason } = decision {
            let message = match fact {
                RoutingFact::Workspace => {
                    describe_workspace(workspace.as_ref().ok_or(Error::Conflict)?)?
                }
                RoutingFact::PreviousRun => input
                    .runtime_facts
                    .get(&fact)
                    .ok_or(Error::Conflict)?
                    .clone(),
            };
            decision = RoutingDecision::Answer {
                artifact_ids: Vec::new(),
                reason,
                message,
            };
        }
        if matches!(decision, RoutingDecision::Dispatch { .. })
            && run.flow_deliveries.len() >= run.flow_step_limit
        {
            decision = RoutingDecision::Blocked {
                reason: "已达到本轮 Capability 交接次数上限".into(),
            };
        }
        let evidence = match &decision {
            RoutingDecision::Dispatch { artifact_ids, .. }
            | RoutingDecision::Complete { artifact_ids, .. }
            | RoutingDecision::Answer { artifact_ids, .. } => artifact_ids.as_slice(),
            RoutingDecision::Blocked { .. } | RoutingDecision::Clarify { .. } => &[],
            RoutingDecision::AnswerFromRuntime { .. } => return Err(Error::Conflict),
        };
        let evidence = evidence
            .iter()
            .map(|id| {
                records
                    .iter()
                    .find(|item| item.id == *id)
                    .ok_or(Error::Conflict)
            })
            .collect::<Result<Vec<&RoutingArtifact>>>()?;
        let mut store = self.store()?;
        for item in &evidence {
            let info = artifacts.read_committed_info(&store, &item.id)?;
            if info.producer_attempt_id != item.attempt {
                return Err(Error::Conflict);
            }
        }
        let input_ids = input
            .deliveries
            .iter()
            .map(|item| item.artifact_id.as_str())
            .collect::<Vec<_>>();
        store.apply_routing_decision(
            &run.id,
            generation,
            sequence,
            &model.version,
            &input_ids,
            &evidence,
            &decision,
        )
    }
}

fn describe_workspace(record: &WorkspaceRecord) -> Result<String> {
    let workspace = ExecutionWorkspace::open(record)?;
    if workspace.is_folder() {
        return Ok(format!(
            "当前执行目录是 {}。会话以普通目录模式运行。",
            record.path
        ));
    }
    let head = record.branch_name().map_or_else(
        || format!("detached HEAD（{}）", record.baseline),
        |branch| format!("分支 {branch}（{}）", record.baseline),
    );
    let source_branch = crate::workspace::checked_out_branch(Path::new(&record.source_root));
    let source = match source_branch.as_deref() {
        Some("HEAD") => "源项目当前处于 detached HEAD。".into(),
        Some(branch) => format!("源项目当前分支是 {branch}。"),
        None => "未能读取源项目当前分支。".into(),
    };
    Ok(format!(
        "当前执行目录是 {}，位于 {head}。{source}",
        record.path
    ))
}

fn summarize_previous(value: &Value) -> String {
    let mut text = format!(
        "Previous task: {}\nState: {}\nOutcome: {}",
        value["goal"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(1000)
            .collect::<String>(),
        value["state"].as_str().unwrap_or_default(),
        value["outcome"].as_str().unwrap_or_default(),
    );
    if let Some(question) = value["clarification"].as_str() {
        text.push_str("\nArchmage's question for the user: ");
        text.extend(question.chars().take(800));
    }
    if let Some(results) = value["results"].as_array() {
        for item in results.iter().rev().take(4) {
            let label = item["capability"].as_str().unwrap_or_default();
            let summary = item["summary"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(450)
                .collect::<String>();
            text.push_str(&format!("\n{label}: {summary}"));
        }
    }
    text
}

pub(super) fn summarize_delivery(output: &Value) -> (String, String) {
    let status = output["status"].as_str().unwrap_or("delivered").to_owned();
    let summary = output["summary_markdown"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(800)
        .collect();
    (status, summary)
}

fn decision_matches_channel(chat: bool, decision: &RoutingDecision) -> bool {
    match decision {
        RoutingDecision::Answer { .. }
        | RoutingDecision::AnswerFromRuntime { .. }
        | RoutingDecision::Clarify { .. } => chat,
        RoutingDecision::Complete { .. } => !chat,
        _ => true,
    }
}

fn validate_decision(input: &RoutingInput, decision: &RoutingDecision) -> bool {
    let (artifact_ids, require_evidence) = match decision {
        RoutingDecision::Dispatch {
            capability_id,
            artifact_ids,
            ..
        } if input
            .members
            .iter()
            .any(|member| member.capability_id == *capability_id)
            && (input.deliveries.is_empty() || !artifact_ids.is_empty()) =>
        {
            (artifact_ids, false)
        }
        RoutingDecision::Complete { artifact_ids, .. }
        | RoutingDecision::Answer { artifact_ids, .. } => (artifact_ids, true),
        RoutingDecision::Blocked { .. } | RoutingDecision::Clarify { .. } => return true,
        RoutingDecision::AnswerFromRuntime { fact, .. } => {
            return input.runtime_facts.contains_key(fact);
        }
        _ => return false,
    };
    if artifact_ids.len() > 4 || (require_evidence && artifact_ids.is_empty()) {
        return false;
    }
    let mut used = HashSet::new();
    artifact_ids.iter().all(|id| {
        used.insert(id)
            && input.deliveries.iter().any(|item| {
                item.artifact_id == *id && (!require_evidence || item.status != "blocked")
            })
    })
}
