use super::*;
use crate::{
    agent::{AgentInstanceInput, ProviderKind},
    capability::{CapabilityConfigurationInput, CustomCapabilityInput, WorkspaceAccess},
    config::Config,
    routing::DEFAULT_ROUTING_MODEL,
    runtime::{ChatSubmitResult, ChatTurnRequest},
    team::TeamGraph,
};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const FIXTURE: &str = r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
  echo 'codex-cli 1.0.0'; exit
fi
if [ "$2" = --help ]; then
  echo '--cd --sandbox --json --output-schema --output-last-message --skip-git-repo-check'; exit
fi
shift
while [ "$#" -gt 0 ]; do
  case "$1" in
    --cd) folder=$2; shift ;;
    --sandbox) sandbox=$2; shift ;;
    --output-last-message) result=$2; shift ;;
  esac
  shift
done
context=$(cat)
case "$context" in
  *'"capability":"custom-'*)
    [ "$sandbox" = read-only ]
    printf '%s' "$context" | grep -q 'Inspect defect reports without changing files'
    echo '{"schema_version":"1","summary_markdown":"Report points to a missing file","status":"completed","details_markdown":"Verify that the expected file exists."}' > "$result"
    ;;
  *'Which branch is checked out?'*'"capability":"coder"'*)
    echo '{"schema_version":"1","summary_markdown":"The worktree is in detached HEAD at 191bd2e. Local branch feat/professors points to the same commit.","status":"implemented","changed_paths":[],"notes":[]}' > "$result"
    ;;
  *'"capability":"coder"'*)
    printf '%s' "$context" | grep -q 'Initial test exposed a defect'
    touch "$folder/fixed"
    echo '{"schema_version":"1","summary_markdown":"Fixed defect","status":"implemented","changed_paths":["fixed"],"notes":[]}' > "$result"
    ;;
  *'"capability":"tester"'*)
    if [ -f "$folder/fixed" ]; then
      printf '%s' "$context" | grep -q 'Fixed defect'
      echo '{"schema_version":"1","summary_markdown":"Retest passed","status":"passed","commands":[{"command":"test -f fixed","exit_code":0,"status":"passed","summary":"Fixed file is present"}],"limitations":[]}' > "$result"
    else
      printf '%s' "$context" | grep -q 'Report points to a missing file'
      echo '{"schema_version":"1","summary_markdown":"Initial test exposed a defect","status":"failed","commands":[{"command":"test -f fixed","exit_code":1,"status":"failed","summary":"Fixed file is missing"}],"limitations":[]}' > "$result"
    fi
    ;;
  *) exit 5 ;;
esac
echo '{"type":"thread.started","thread_id":"fixture"}'
echo '{"type":"turn.completed","usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1}}'
"#;

#[tokio::test]
async fn routed_chat_dispatches_revisits_and_completes_from_deliverable_evidence() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("workspace");
    let executable = temp.path().join("codex-fixture");
    fs::create_dir(&folder).unwrap();
    fs::write(&executable, FIXTURE).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config::resolve(Some(&temp.path().join("state")), None).unwrap();
    let mut runtime = Runtime::open(config.clone()).unwrap();
    let settings = RoutingConfigStore::new_for_test(&config.data_root);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    settings
        .save(
            &format!("http://{}", listener.local_addr().unwrap()),
            DEFAULT_ROUTING_MODEL,
            Some("test-key"),
        )
        .unwrap();
    runtime.routing_settings = Arc::new(settings);

    let agents = runtime.agent_service();
    agents
        .save(&AgentInstanceInput {
            id: "fixture".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Fixture".into(),
            executable_path: Some(executable),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: json!({}),
            enabled: true,
        })
        .unwrap();
    for capability in ["coder", "tester", "reviewer"] {
        agents.bind(capability, "fixture").unwrap();
    }
    let custom = runtime
        .capability_service()
        .create(&CustomCapabilityInput {
            display_name: "Report triage".into(),
            description: "Inspect defect reports without changing files".into(),
            icon: None,
            agent_instance_id: "fixture".into(),
            workspace_access: WorkspaceAccess::ReadOnly,
        })
        .unwrap();
    let route_first = custom.key.clone();
    let graph = serde_json::from_value::<TeamGraph>(json!({
        "mode":"routed","nodes":[{"capability":"coder","x":0,"y":0},{"capability":"tester","x":0,"y":0},{"capability":custom.key,"x":0,"y":0},{"capability":"reviewer","x":0,"y":0}],"edges":[]
    })).unwrap();
    let team = runtime.team_service().create("Dynamic", &graph).unwrap();

    let server = tokio::spawn(async move {
        for (index, (target, expected)) in [
            (route_first.as_str(), None),
            ("tester", Some("completed")),
            ("coder", Some("failed")),
            ("tester", Some("implemented")),
            ("answer", Some("passed")),
            ("coder", None),
            ("answer", Some("implemented")),
            ("clarify", None),
            ("blocked", None),
        ]
        .into_iter()
        .enumerate()
        {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(stream.read_u8().await.unwrap());
            }
            let length = String::from_utf8(headers)
                .unwrap()
                .lines()
                .find_map(|entry| entry.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut payload = vec![0; length];
            stream.read_exact(&mut payload).await.unwrap();
            let message: Value = serde_json::from_slice(&payload).unwrap();
            let input: Value =
                serde_json::from_str(message["messages"][1]["content"].as_str().unwrap()).unwrap();
            let branch_question = (5..7).contains(&index);
            assert_eq!(
                input["task"],
                match index {
                    5 | 6 => "Which branch is checked out?",
                    7 => "Publish to the target endpoint",
                    8 => "Use staging",
                    _ => "Verify and fix the defect",
                }
            );
            if index == 8 {
                assert!(
                    input["previous_result"]
                        .as_str()
                        .unwrap()
                        .contains("Which endpoint should I use?")
                );
            }
            let system = message["messages"][0]["content"].as_str().unwrap();
            if branch_question && target == "answer" {
                assert!(system.contains("answer"));
                assert!(
                    input["deliveries"][0]["summary"]
                        .as_str()
                        .unwrap()
                        .contains("detached HEAD")
                );
                assert!(
                    input["members"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|member| member["capability_id"] == "reviewer")
                );
            }
            assert!(
                index >= 5
                    || input["members"].as_array().unwrap().iter().any(|member| {
                        member["capability_id"] == route_first
                            && member["description"]
                                .as_str()
                                .unwrap()
                                .contains("Inspect defect reports")
                    })
            );
            let evidence = if let Some(status) = expected {
                assert_eq!(input["deliveries"][0]["status"], status);
                vec![input["deliveries"][0]["artifact_id"].clone()]
            } else {
                assert_eq!(input["deliveries"], json!([]));
                vec![]
            };
            let decision = match target {
                "answer" => json!({
                    "action":"answer", "artifact_ids":evidence, "reason":"The evidence answers the task",
                    "message": if branch_question { "The worktree is in detached HEAD at 191bd2e." } else { "The defect was fixed and the retest passed." }
                }),
                "clarify" => {
                    json!({"action":"clarify","reason":"The user must choose the destination","question":"Which endpoint should I use?"})
                }
                "blocked" => {
                    json!({"action":"blocked","reason":"The Team cannot publish to staging"})
                }
                _ => {
                    json!({"action":"dispatch","capability_id":target,"artifact_ids":evidence,"reason":"Next step"})
                }
            };
            let response = json!({"choices":[{"finish_reason":"stop","message":{"content":decision.to_string()}}]}).to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).as_bytes()).await.unwrap();
        }
    });
    let submission = runtime
        .submit_chat_turn(ChatTurnRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            chat_id: None,
            project_id: None,
            folder: Some(folder.clone()),
            goal: "Verify and fix the defect".into(),
            team_id: team.id.clone(),
            target_branch: None,
            parent_run_id: None,
            confirmation: None,
        })
        .await
        .unwrap();
    assert!(matches!(
        submission.result,
        ChatSubmitResult::Accepted { .. }
    ));
    let mut changed: CapabilityConfigurationInput =
        serde_json::from_value(serde_json::to_value(&custom).unwrap()).unwrap();
    changed.description = "Updated after the Run was created".into();
    runtime
        .capability_service()
        .save_with_workspace_access(&changed, Some(WorkspaceAccess::WorkspaceWrite))
        .unwrap();
    let result = runtime
        .run_chat_to_terminal(submission.prepared.unwrap())
        .await
        .unwrap();
    assert_eq!(result.state, "completed");
    assert_eq!(
        result
            .flow_deliveries
            .iter()
            .map(|delivery| delivery.target.as_str())
            .collect::<Vec<_>>(),
        [custom.key.as_str(), "tester", "coder", "tester"]
    );
    assert_ne!(
        result.flow_deliveries[1].attempt_id,
        result.flow_deliveries[3].attempt_id
    );
    assert!(folder.join("fixed").is_file());
    let events = runtime.events(&result.id, 0).unwrap();
    assert!(
        events
            .iter()
            .all(|event| event.event_type != "archmage.progress")
    );
    let decisions = events
        .iter()
        .filter(|event| event.event_type == "routing.decided")
        .collect::<Vec<_>>();
    assert!(decisions[0].payload["triggerAttemptId"].is_null());
    for (decision, reply) in decisions[1..].iter().zip(&result.flow_deliveries) {
        assert_eq!(
            decision.payload["triggerAttemptId"].as_str(),
            reply.attempt_id.as_deref()
        );
    }
    assert_eq!(
        runtime
            .events(&result.id, 0)
            .unwrap()
            .iter()
            .filter(|event| event.event_type == "routing.decided")
            .count(),
        5
    );
    let final_messages = events
        .iter()
        .filter(|event| event.event_type == "archmage.final")
        .collect::<Vec<_>>();
    assert_eq!(final_messages.len(), 1);
    assert_eq!(
        final_messages[0].payload["message"],
        "The defect was fixed and the retest passed."
    );

    let fixed_team = runtime.team_service().create("Coder and Reviewer", &serde_json::from_value(json!({
        "mode":"flow","nodes":[{"capability":"coder","x":0,"y":0},{"capability":"reviewer","x":1,"y":0}],
        "edges":[{"from":"coder","to":"reviewer"}],"entry":"coder","terminal":"reviewer"
    })).unwrap()).unwrap();
    let branch_turn = runtime
        .submit_chat_turn(ChatTurnRequest {
            request_id: uuid::Uuid::new_v4().to_string(),
            chat_id: None,
            project_id: None,
            folder: Some(folder),
            goal: "Which branch is checked out?".into(),
            team_id: fixed_team.id.clone(),
            target_branch: None,
            parent_run_id: None,
            confirmation: None,
        })
        .await
        .unwrap();
    let ChatSubmitResult::Accepted { chat_id, .. } = branch_turn.result else {
        panic!("expected accepted branch task")
    };
    let branch_run = runtime
        .run_chat_to_terminal(branch_turn.prepared.unwrap())
        .await
        .unwrap();
    assert_eq!(branch_run.state, "completed");
    assert_eq!(branch_run.team.unwrap().graph.mode, TeamMode::Routed);
    assert_eq!(
        runtime
            .team_service()
            .list()
            .unwrap()
            .into_iter()
            .find(|team| team.id == fixed_team.id)
            .unwrap()
            .graph
            .mode,
        TeamMode::Flow
    );
    assert_eq!(branch_run.flow_deliveries.len(), 1);
    assert_eq!(branch_run.flow_deliveries[0].target, "coder");
    let final_answer = runtime
        .events(&branch_run.id, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "archmage.final")
        .unwrap();
    assert!(
        final_answer.payload["message"]
            .as_str()
            .unwrap()
            .starts_with("The worktree is in detached HEAD")
    );
    let follow_up = |goal: &str, parent_run_id: String| ChatTurnRequest {
        request_id: uuid::Uuid::new_v4().to_string(),
        chat_id: Some(chat_id.clone()),
        project_id: None,
        folder: None,
        goal: goal.to_owned(),
        team_id: fixed_team.id.clone(),
        target_branch: None,
        parent_run_id: Some(parent_run_id),
        confirmation: None,
    };
    let turn = runtime
        .submit_chat_turn(follow_up("Publish to the target endpoint", branch_run.id))
        .await
        .unwrap();
    let waiting = turn.prepared.as_ref().unwrap().run_id.clone();
    assert!(
        runtime
            .submit_chat_turn(follow_up("Use staging", waiting.clone()))
            .await
            .is_err()
    );
    let question = runtime
        .run_chat_to_terminal(turn.prepared.unwrap())
        .await
        .unwrap();
    assert_eq!(question.state, "blocked");
    assert!(question.flow_deliveries.is_empty());
    let question_event = runtime
        .events(&waiting, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "archmage.final")
        .unwrap();
    assert_eq!(question_event.payload["kind"], "clarification");
    assert_eq!(
        question_event.payload["message"],
        "Which endpoint should I use?"
    );
    let next = runtime
        .submit_chat_turn(follow_up("Use staging", waiting.clone()))
        .await
        .unwrap();
    let blocked = runtime
        .run_chat_to_terminal(next.prepared.unwrap())
        .await
        .unwrap();
    assert_ne!(blocked.id, waiting);
    assert_eq!(blocked.workspace, question.workspace);
    let block_event = runtime
        .events(&blocked.id, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "archmage.final")
        .unwrap();
    assert_eq!(block_event.payload["kind"], "blocked");
    server.await.unwrap();
}

#[test]
fn decisions_require_team_members_and_current_nonblocked_completion_evidence() {
    let mut input = RoutingInput {
        task: "Review changes".into(),
        members: vec![RoutingMember {
            capability_id: "reviewer".into(),
            description: "Review changes".into(),
        }],
        previous_result: Some("Previous Run passed".into()),
        deliveries: vec![],
    };
    let outside_team = RoutingDecision::Dispatch {
        capability_id: "coder".into(),
        artifact_ids: vec![],
        reason: "Modify source".into(),
    };
    let complete = RoutingDecision::Complete {
        artifact_ids: vec!["artifact".into()],
        reason: "Review ended".into(),
    };
    assert!(!validate_decision(&input, &outside_team));
    assert!(!validate_decision(&input, &complete));
    input.deliveries.push(RoutingDelivery {
        artifact_id: "artifact".into(),
        capability_id: "reviewer".into(),
        status: "blocked".into(),
        summary: "Missing required evidence".into(),
    });
    assert!(!validate_decision(&input, &complete));
    input.deliveries[0].status = "changes_requested".into();
    assert!(validate_decision(&input, &complete));
}
