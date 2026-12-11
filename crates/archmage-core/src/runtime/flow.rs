use super::{
    Runtime,
    dispatch::{
        capability, error_code, persistent_provider_config, private_dir, provider_execution,
        workspace_instructions,
    },
};
use crate::{
    artifact::ArtifactStore,
    capability::{CapabilityKind, WorkspaceAccess},
    context::{ContextRef, ContextRole, resolve_delivery_context},
    contract::{
        CUSTOM_OUTPUT_SCHEMA, ContractContext, flow_output_schema, validate_custom_output,
        validate_flow_output, validate_output,
    },
    error::{Error, Result},
    provider::{
        codex::Sandbox,
        executor::{self, ProviderLifecycle},
        pool::SidecarKey,
    },
    store::{AttemptOutcome, FlowDelivery, Store},
    workspace::ExecutionWorkspace,
};
use serde_json::json;
use std::{collections::HashMap, fs};

impl Runtime {
    pub(super) async fn run_flow_to_terminal(
        &self,
        run_id: &str,
        generation: i64,
    ) -> Result<super::RunSnapshot> {
        let initial = self.snapshot(run_id)?;
        let graph = &initial.team.as_ref().ok_or(Error::Conflict)?.graph;
        let entry = graph.entry.as_deref().ok_or(Error::Conflict)?;
        self.store()?
            .enqueue_flow_entry(run_id, generation, entry)?;

        loop {
            let run = self.snapshot(run_id)?;
            if matches!(run.state.as_str(), "completed" | "blocked") {
                return Ok(run);
            }
            if run.state != "running" {
                return Err(Error::Preflight(format!(
                    "flow run {run_id} is {}",
                    run.state
                )));
            }
            if step_limit_reached(&run.flow_deliveries, run.flow_step_limit) {
                self.store()?
                    .fail_flow_run(run_id, generation, "flow_step_limit_reached")?;
                return Err(Error::Limit("flow_step_limit_reached".into()));
            }
            let delivery = self.store()?.claim_flow_delivery(run_id, generation)?;
            let Some(delivery) = delivery else {
                let code = if run
                    .flow_deliveries
                    .iter()
                    .any(|item| item.state == "running")
                {
                    "flow_delivery_stuck"
                } else {
                    "flow_exhausted_without_terminal"
                };
                self.store()?.fail_flow_run(run_id, generation, code)?;
                return Err(Error::Preflight(code.into()));
            };
            if let Err(error) = self
                .dispatch_flow_delivery(&run, &delivery, generation)
                .await
            {
                if self.snapshot(run_id)?.state == "running" {
                    let _ = self
                        .store()?
                        .fail_flow_run(run_id, generation, error_code(&error));
                }
                return Err(error);
            }
        }
    }

    pub(super) async fn dispatch_flow_delivery(
        &self,
        run: &super::RunSnapshot,
        delivery: &FlowDelivery,
        generation: i64,
    ) -> Result<()> {
        let mut store = self.store()?;
        store.prepare_flow_node(&run.id, &delivery.target, generation)?;
        let node = store
            .nodes(&run.id)?
            .into_iter()
            .find(|node| node.key == delivery.target)
            .ok_or(Error::Conflict)?;
        store.ready_node(&node.id, node.revision)?;
        let attempt = store.begin_attempt(&node.id, node.revision + 1)?;
        store.bind_flow_attempt(&delivery.id, generation, &attempt.id)?;
        let result = self
            .execute_flow_attempt(
                run,
                delivery,
                &node.id,
                &attempt.id,
                attempt.revision,
                generation,
                &mut store,
            )
            .await;
        if let Err(error) = &result
            && let Ok(active) = store.attempt(&attempt.id)
        {
            let outcome = AttemptOutcome::Failed(error_code(error).into());
            if active.state == "running" {
                let _ =
                    store.finish_attempt_owned(&attempt.id, active.revision, generation, outcome);
            } else if active.state == "starting" {
                let _ = store.finish_attempt(&attempt.id, active.revision, outcome);
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_flow_attempt(
        &self,
        run: &super::RunSnapshot,
        delivery: &FlowDelivery,
        node_id: &str,
        attempt_id: &str,
        attempt_revision: i64,
        generation: i64,
        store: &mut Store,
    ) -> Result<()> {
        let key = delivery.target.as_str();
        let graph = &run.team.as_ref().ok_or(Error::Conflict)?.graph;
        let routed = graph.mode == crate::team::TeamMode::Routed;
        let configuration = run.capability_configurations.get(key);
        let role = match capability(key) {
            Ok(kind) => ContextRole::Builtin(kind),
            Err(error) if routed => ContextRole::Custom(
                configuration
                    .filter(|item| item.workspace_access.is_some())
                    .ok_or(error)?,
            ),
            Err(error) => return Err(error),
        };
        let binding = run.agent_bindings.get(key).ok_or(Error::Conflict)?;
        let workspace_record = store.workspace_for_run(&run.id)?;
        let workspace = ExecutionWorkspace::open(&workspace_record)?;
        let artifacts = ArtifactStore::open(&self.config.data_root.join("artifacts"))?;
        let repo_view = workspace.snapshot()?;
        let mut inputs = HashMap::from([
            (
                "goal".into(),
                ContextRef::WorkflowInput {
                    value: json!(run.goal),
                },
            ),
            (
                "repo_view".into(),
                ContextRef::WorkspaceSnapshot { value: repo_view },
            ),
        ]);
        if let Some(value) = self.chat_continuation(&run.id, store, &artifacts)? {
            inputs.insert("continuation".into(), ContextRef::WorkflowInput { value });
        }
        if let Some(artifact_id) = &delivery.payload_artifact_id {
            inputs.insert(
                "incoming".into(),
                ContextRef::CommittedNodeOutput {
                    artifact_id: artifact_id.clone(),
                },
            );
        }
        if routed
            && let Some(references) = delivery
                .routing
                .as_ref()
                .and_then(|decision| decision["artifact_ids"].as_array())
        {
            for (index, reference) in references.iter().enumerate().skip(1) {
                if let Some(artifact_id) = reference.as_str() {
                    inputs.insert(
                        format!("handoff_{}", index + 1),
                        ContextRef::CommittedNodeOutput {
                            artifact_id: artifact_id.to_owned(),
                        },
                    );
                }
            }
        }
        if let Some(changeset_id) = store.flow_source_changeset(&delivery.id)? {
            inputs.insert(
                "changeset".into(),
                ContextRef::Artifact {
                    artifact_id: changeset_id,
                },
            );
        }
        let previous = store.optional_node_result(&run.id, key)?;
        if let Some(previous) = &previous {
            inputs.insert(
                "previous_result".into(),
                ContextRef::CommittedNodeOutput {
                    artifact_id: previous.result_artifact_id.clone(),
                },
            );
        }
        let neighbors = graph
            .edges
            .iter()
            .filter(|edge| edge.from == key)
            .map(|edge| edge.to.as_str())
            .collect::<Vec<_>>();
        let instructions = if routed {
            format!(
                "{}\n{}\nAnother component decides the next Capability. Return only the role deliverable. Report any blockers and which work was actually performed.",
                configuration
                    .map(|item| item.extra_instructions.as_str())
                    .unwrap_or(""),
                workspace_instructions(&workspace, &workspace_record.branch)
            )
        } else {
            format!(
                "{}\n{}\nThis is a message-flow Team. Incoming delivery sequence: {}. Outgoing recipients: {}. Terminal capability: {}. Return the role deliverable and routing envelope together. Choose continue with at least one outgoing recipient, complete only if you are the terminal capability, or blocked with no recipients when work cannot proceed. Do not invent handoffs or tests that are not in the supplied context.",
                configuration
                    .map(|item| item.extra_instructions.as_str())
                    .unwrap_or(""),
                workspace_instructions(&workspace, &workspace_record.branch),
                delivery.sequence,
                neighbors.join(", "),
                graph.terminal.as_deref().unwrap_or("")
            )
        };
        let context = resolve_delivery_context(
            role,
            routed,
            configuration
                .map(|item| item.prompt_version.as_str())
                .unwrap_or(crate::capability::BUILTIN_PROMPT_VERSION),
            &instructions,
            configuration
                .map(|item| item.skills.as_slice())
                .unwrap_or(&[]),
            configuration
                .map(|item| item.tools.as_slice())
                .unwrap_or(&[]),
            previous.as_ref().map(|result| &result.output),
            inputs,
            &artifacts,
            store,
        )?;
        let context_id = store.persist_context(&run.id, node_id, &context)?;
        store.bind_attempt_context(attempt_id, &context_id)?;

        let attempt_dir = self.config.data_root.join("attempts").join(attempt_id);
        private_dir(&attempt_dir)?;
        let schema_path = attempt_dir.join("schema.json");
        let schema = match role {
            ContextRole::Builtin(kind) if routed => kind.schema().to_owned(),
            ContextRole::Builtin(kind) => flow_output_schema(kind)?,
            ContextRole::Custom(_) => CUSTOM_OUTPUT_SCHEMA.to_owned(),
        };
        fs::write(&schema_path, &schema)?;
        let sandbox = match role {
            ContextRole::Builtin(CapabilityKind::Coder | CapabilityKind::Tester) => {
                Sandbox::WorkspaceWrite
            }
            ContextRole::Custom(config)
                if config.workspace_access == Some(WorkspaceAccess::WorkspaceWrite) =>
            {
                Sandbox::WorkspaceWrite
            }
            _ => Sandbox::ReadOnly,
        };
        let folder_baseline = workspace.folder_baseline(sandbox == Sandbox::WorkspaceWrite)?;
        let diagnostics_dir = attempt_dir.join("diagnostics");
        let auth_identity = crate::agent::credentials::execution_identity(
            store,
            &binding.agent_instance_id,
            binding.provider_kind,
        )?;
        let environment =
            crate::agent::credentials::run_environment(store, auth_identity.as_ref())?;
        let credential_revision = auth_identity
            .as_ref()
            .and_then(|identity| identity.credential_ref.clone());
        let result = if matches!(
            binding.provider_kind,
            crate::agent::ProviderKind::DeepseekHarness | crate::agent::ProviderKind::Qoder
        ) {
            let schema: serde_json::Value = serde_json::from_str(&schema)
                .map_err(|error| Error::Preflight(error.to_string()))?;
            let session = persistent_provider_config(
                binding,
                workspace.root().to_path_buf(),
                diagnostics_dir,
                sandbox,
                self.config
                    .data_root
                    .join("provider-sessions")
                    .join(&run.id)
                    .join(key),
                &self.config,
                environment,
            )?;
            self.provider_pool
                .invoke_main(
                    SidecarKey::new(&run.id, key).with_credential(credential_revision),
                    session,
                    attempt_id,
                    &context.rendered,
                    &schema,
                    |event| match event {
                        ProviderLifecycle::Spawned(identity) => store.attach_attempt_process(
                            attempt_id,
                            attempt_revision,
                            generation,
                            &identity,
                        ),
                        ProviderLifecycle::Progress(progress) => {
                            store.record_agent_progress(attempt_id, generation, &progress)
                        }
                    },
                )
                .await
        } else {
            let invocation = provider_execution(
                binding,
                workspace.root().to_path_buf(),
                schema_path,
                attempt_dir.join("result.json"),
                diagnostics_dir,
                sandbox,
                &self.config,
            );
            executor::invoke_with_environment(
                &invocation,
                &context.rendered,
                workspace.is_folder(),
                environment,
                |event| match event {
                    ProviderLifecycle::Spawned(identity) => store.attach_attempt_process(
                        attempt_id,
                        attempt_revision,
                        generation,
                        &identity,
                    ),
                    ProviderLifecycle::Progress(progress) => {
                        store.record_agent_progress(attempt_id, generation, &progress)
                    }
                },
            )
            .await
        };
        if let Err(error) = &result {
            crate::agent::credentials::record_run_auth_failure(
                store,
                auth_identity.as_ref(),
                error,
            )?;
        }
        let outcome = result?;
        if workspace_record.directory_identity.is_some() {
            ExecutionWorkspace::open(&workspace_record)?;
        }
        let bytes = serde_json::to_vec(&outcome.result)
            .map_err(|error| Error::Preflight(error.to_string()))?;
        let (deliverable, routing) = match role {
            ContextRole::Builtin(kind) => {
                let contract = flow_contract_context(kind, delivery, store, routed)?;
                if routed {
                    (validate_output(kind, &bytes, &contract)?, None)
                } else {
                    let (deliverable, routing) =
                        validate_flow_output(kind, &bytes, &contract, graph)?;
                    (deliverable, Some(routing))
                }
            }
            ContextRole::Custom(_) => (validate_custom_output(&bytes)?, None),
        };
        let result_artifact = artifacts.publish(store, attempt_id, &bytes, "application/json")?;
        let changeset = workspace.publish_attempt_changeset(
            &artifacts,
            store,
            attempt_id,
            matches!(role, ContextRole::Builtin(CapabilityKind::Coder))
                || (matches!(role, ContextRole::Custom(_)) && sandbox == Sandbox::WorkspaceWrite),
            folder_baseline,
        )?;
        store.persist_flow_delivery(
            &delivery.id,
            generation,
            attempt_id,
            &result_artifact,
            changeset.as_deref(),
            &deliverable,
            &outcome.conversation_id,
            routing.as_ref().map(|route| {
                (
                    route.next.as_slice(),
                    route.decision == "complete",
                    route.decision == "blocked",
                )
            }),
        )
    }
}

fn step_limit_reached(deliveries: &[FlowDelivery], limit: usize) -> bool {
    deliveries
        .iter()
        .filter(|item| item.state == "completed")
        .count()
        >= limit
}

fn flow_contract_context(
    kind: CapabilityKind,
    delivery: &FlowDelivery,
    store: &Store,
    routed: bool,
) -> Result<ContractContext> {
    if kind != CapabilityKind::Reviewer {
        return Ok(ContractContext::default());
    }
    if routed {
        let selected = delivery
            .routing
            .as_ref()
            .and_then(|value| value["artifact_ids"].as_array());
        let tester_accepted = store
            .routing_artifacts(&delivery.run_id)?
            .iter()
            .filter(|record| record.capability == "tester")
            .find(|record| {
                selected.is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(&record.id)))
            })
            .is_none_or(|record| {
                !matches!(record.output["status"].as_str(), Some("failed" | "blocked"))
            });
        return Ok(ContractContext { tester_accepted });
    }
    let tester_accepted = if let Some(source) = &delivery.source_attempt_id {
        let attempt = store.attempt(source)?;
        attempt
            .output
            .as_ref()
            .is_none_or(|value| value["status"] != "failed" && value["status"] != "blocked")
    } else {
        true
    };
    Ok(ContractContext { tester_accepted })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_delivery_is_stopped_after_twenty_four_completed_steps() {
        let mut deliveries = (0..25)
            .map(|sequence| FlowDelivery {
                id: sequence.to_string(),
                run_id: "run".into(),
                sequence,
                source_attempt_id: None,
                target: "coder".into(),
                payload_artifact_id: None,
                state: "completed".into(),
                attempt_id: None,
                routing: None,
                output: None,
            })
            .collect::<Vec<_>>();
        deliveries[24].state = "queued".into();
        assert!(step_limit_reached(&deliveries, 24));
        deliveries[23].state = "queued".into();
        assert!(!step_limit_reached(&deliveries, 24));
    }
}

#[cfg(test)]
mod routed_tests {
    use crate::runtime::routing::summarize_delivery;
    use serde_json::json;

    #[test]
    fn routing_summary_omits_raw_output_and_preserves_test_result() {
        let result = json!({
            "status": "failed",
            "summary_markdown": "Two assertions failed",
            "private_log": "unused"
        });
        let (status, summary) = summarize_delivery(&result);
        assert_eq!(status, "failed");
        assert_eq!(summary, "Two assertions failed");
    }
}
