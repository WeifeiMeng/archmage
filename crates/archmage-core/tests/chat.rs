#![cfg(unix)]

use archmage_core::{
    agent::{AgentInstanceInput, ProviderKind},
    config::Config,
    runtime::{ChatSubmitResult, ChatTurnRequest, Runtime},
    team::TeamGraph,
};
use serde_json::json;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, fs::symlink},
    path::Path,
    process::Command,
};

const FAKE_CODEX: &str = r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
  printf '%s\n' 'codex-cli 1.0.0'
  exit
fi
if [ "$2" = --help ]; then
  printf '%s\n' '--cd --sandbox --json --output-schema --output-last-message --skip-git-repo-check'
  exit
fi
shift
folder_flag=no
while [ "$#" -gt 0 ]; do
  case "$1" in
    --cd) folder=$2; shift ;;
    --sandbox) mode=$2; shift ;;
    --output-last-message) result=$2; shift ;;
    --skip-git-repo-check) folder_flag=yes ;;
  esac
  shift
done
context=$(cat)
if [ ! -e "$folder/.git" ]; then
  [ "$folder_flag" = yes ]
fi
if [ "$mode" = workspace-write ]; then
  case "$context" in
    *'"goal":"follow-up"'*)
      [ -f "$folder/previous.txt" ]
      printf '%s' "$context" | grep -q 'First task result'
      printf '%s' "$context" | grep -q 'workspaceSnapshotId'
      printf '%s' 'continued' > "$folder/test.txt"
      ;;
    *'"goal":"continue after cancellation"'*)
      [ -f "$folder/previous.txt" ]
      ;;
    *'"goal":"wait for cancellation"'*)
      printf '%s' 'partial edit' > "$folder/previous.txt"
      touch "$folder/waiting"
      while :; do sleep 0.05; done
      ;;
    *) printf '%s' 'first edit' > "$folder/previous.txt" ;;
  esac
  printf '%s\n' '{"deliverable":{"schema_version":"1","summary_markdown":"First task result","status":"implemented","changed_paths":[],"notes":[]},"routing":{"decision":"continue","next":["designer"]}}' > "$result"
else
  printf '%s\n' '{"deliverable":{"schema_version":"1","summary_markdown":"Design result","design_markdown":"details","acceptance_criteria":["verify"],"implementation_steps":["test"]},"routing":{"decision":"complete","next":[]}}' > "$result"
fi
printf '%s\n' '{"type":"thread.started","thread_id":"fake-codex-task"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"message","type":"agent_message","text":"Visible Capability reply"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"cached_input_tokens":0,"output_tokens":1}}'
"#;

fn setup(base: &Path) -> (Runtime, Config, String, String) {
    let binary = base.join("codex-fixture");
    fs::write(&binary, FAKE_CODEX).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config::resolve(Some(&base.join("app-data")), None).unwrap();
    let runtime = Runtime::open(config.clone()).unwrap();
    let agents = runtime.agent_service();
    agents
        .save(&AgentInstanceInput {
            id: "chat-test-codex".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Chat fixture Agent".into(),
            executable_path: Some(binary),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: json!({}),
            enabled: true,
        })
        .unwrap();
    for capability in ["coder", "designer"] {
        agents.bind(capability, "chat-test-codex").unwrap();
    }
    let graph: TeamGraph = serde_json::from_value(json!({
        "mode":"flow","entry":"coder","terminal":"designer",
        "nodes":[{"capability":"coder","x":0,"y":0},{"capability":"designer","x":100,"y":0}],
        "edges":[{"from":"coder","to":"designer"}]
    }))
    .unwrap();
    let first = runtime.team_service().create("Build", &graph).unwrap();
    let second = runtime.team_service().create("Test", &graph).unwrap();
    (runtime, config, first.id, second.id)
}

fn message(team: &str, goal: &str) -> ChatTurnRequest {
    ChatTurnRequest {
        request_id: uuid::Uuid::new_v4().to_string(),
        chat_id: None,
        project_id: None,
        folder: None,
        goal: goal.into(),
        team_id: team.into(),
        target_branch: None,
        parent_run_id: None,
        confirmation: None,
    }
}

fn accepted(result: ChatSubmitResult) -> (String, String) {
    match result {
        ChatSubmitResult::Accepted { chat_id, run_id } => (chat_id, run_id),
        other => panic!("expected accepted, received {other:?}"),
    }
}

fn git(repo: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .args(args)
            .current_dir(repo)
            .status()
            .unwrap()
            .success()
    );
}

#[tokio::test]
async fn projects_bind_folders_and_preserve_temporary_conversations() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, config, team, _) = setup(temp.path());
    let folder = temp.path().join("project");
    let other_folder = temp.path().join("other");
    fs::create_dir(&folder).unwrap();
    fs::create_dir(&other_folder).unwrap();

    let project = runtime.create_project("  Product  ", &folder).unwrap();
    assert_eq!(project.name, "Product");
    assert_eq!(project.folder, folder.canonicalize().unwrap());
    assert_eq!(project.workspace_kind, "folder");
    assert!(runtime.list_chats().unwrap().is_empty());
    assert!(runtime.list_runs().unwrap().is_empty());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);

    let alias = temp.path().join("alias");
    symlink(&folder, &alias).unwrap();
    assert!(runtime.create_project("Duplicate", &alias).is_err());
    let other = runtime.create_project("Other", &other_folder).unwrap();

    let runtime = Runtime::open(config).unwrap();
    assert_eq!(runtime.list_projects().unwrap().len(), 2);
    let first = runtime
        .submit_chat_turn(
            serde_json::from_value(json!({
                "requestId": uuid::Uuid::new_v4().to_string(),
                "projectId": project.id,
                "teamId": team,
                "goal": "first project chat"
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    let (project_chat, project_run) = accepted(first.result);
    assert_eq!(
        runtime.snapshot(&project_run).unwrap().workspace.unwrap(),
        project.folder
    );
    runtime
        .run_chat_to_terminal(first.prepared.unwrap())
        .await
        .unwrap();

    let mut message = message(&team, "temporary");
    message.folder = Some(folder);
    let temporary = runtime.submit_chat_turn(message).await.unwrap();
    let (temporary_chat, temporary_run) = accepted(temporary.result);
    let before = runtime.snapshot(&temporary_run).unwrap().workspace;
    assert!(
        runtime
            .assign_chat_project(&temporary_chat, &other.id)
            .is_err()
    );
    runtime
        .assign_chat_project(&temporary_chat, &project.id)
        .unwrap();
    runtime
        .assign_chat_project(&temporary_chat, &project.id)
        .unwrap();
    let chats = runtime.list_chats().unwrap();
    assert_eq!(chats.len(), 2);
    assert!(
        chats
            .iter()
            .all(|chat| chat.project_id.as_deref() == Some(project.id.as_str()))
    );
    assert!(chats.iter().any(|chat| chat.id == project_chat));
    assert_eq!(runtime.snapshot(&temporary_run).unwrap().workspace, before);
    runtime
        .run_chat_to_terminal(temporary.prepared.unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn git_project_chats_get_independent_worktrees_without_new_branches() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, _, team, _) = setup(temp.path());
    let folder = temp.path().join("project");
    fs::create_dir(&folder).unwrap();
    git(&folder, &["init", "-qb", "project-source"]);
    fs::write(folder.join("README"), "baseline").unwrap();
    git(&folder, &["add", "README"]);
    git(
        &folder,
        &[
            "-c",
            "user.name=Chat Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-qm",
            "base",
        ],
    );
    let project = runtime.create_project("Git project", &folder).unwrap();
    assert_eq!(project.workspace_kind, "git_worktree");

    let mut workspaces = Vec::new();
    for goal in ["first project task", "second project task"] {
        let mut request = message(&team, goal);
        request.project_id = Some(project.id.clone());
        let submission = runtime.submit_chat_turn(request).await.unwrap();
        let (chat_id, run_id) = accepted(submission.result);
        let path = runtime.snapshot(&run_id).unwrap().workspace.unwrap();
        assert_ne!(path, project.folder);
        assert!(runtime.list_chats().unwrap().iter().any(|chat| {
            chat.id == chat_id
                && chat.project_id.as_deref() == Some(project.id.as_str())
                && chat.branch.is_none()
        }));
        workspaces.push((path, submission.prepared.unwrap()));
    }
    assert_ne!(workspaces[0].0, workspaces[1].0);
    let branches = Command::new("git")
        .args(["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .current_dir(&folder)
        .output()
        .unwrap();
    assert!(branches.status.success());
    assert_eq!(
        String::from_utf8(branches.stdout).unwrap().trim(),
        "project-source"
    );
    for (path, prepared) in workspaces {
        runtime.run_chat_to_terminal(prepared).await.unwrap();
        assert!(path.join("previous.txt").exists());
    }
    assert!(!folder.join("previous.txt").exists());
}

#[tokio::test]
async fn folder_and_git_chats_keep_workspace_and_previous_results_when_team_changes() {
    for (use_git, branch) in [(false, None), (true, None), (true, Some("export-tests"))] {
        let temp = tempfile::tempdir().unwrap();
        let (runtime, config, first_team, second_team) = setup(temp.path());
        let folder = temp.path().join("project");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("README"), "baseline").unwrap();
        if use_git {
            git(&folder, &["init", "-q"]);
            git(&folder, &["add", "README"]);
            git(
                &folder,
                &[
                    "-c",
                    "user.name=Chat Test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-qm",
                    "base",
                ],
            );
        }
        let mut first = message(&first_team, "first");
        first.folder = Some(folder.clone());
        first.target_branch = branch.map(str::to_owned);
        let repeat = serde_json::to_value(&first).unwrap();
        let submission = runtime.submit_chat_turn(first).await.unwrap();
        let (chat, first_run) = accepted(submission.result);
        let duplicate = runtime
            .submit_chat_turn(serde_json::from_value(repeat).unwrap())
            .await
            .unwrap();
        assert_eq!(
            accepted(duplicate.result),
            (chat.clone(), first_run.clone())
        );
        assert!(duplicate.prepared.is_none());

        let workspace = runtime
            .run_chat_to_terminal(submission.prepared.unwrap())
            .await
            .unwrap()
            .workspace
            .unwrap();
        assert_eq!(workspace == folder.canonicalize().unwrap(), !use_git);
        assert_eq!(folder.join("previous.txt").exists(), !use_git);
        assert_eq!(folder.join(".git").exists(), use_git);
        assert!(workspace.join("previous.txt").exists());
        assert_eq!(
            runtime.list_run_attempt_results(&first_run).unwrap().len(),
            2
        );

        let runtime = Runtime::open(config).unwrap();
        let mut second = message(&second_team, "follow-up");
        second.chat_id = Some(chat.clone());
        second.parent_run_id = Some(first_run.clone());
        let submission = runtime.submit_chat_turn(second).await.unwrap();
        let (second_chat, second_run) = accepted(submission.result);
        assert_eq!(chat, second_chat);
        assert_ne!(first_run, second_run);
        let result = runtime
            .run_chat_to_terminal(submission.prepared.unwrap())
            .await
            .unwrap();
        assert_eq!(result.workspace.as_deref(), Some(workspace.as_path()));
        assert_eq!(
            fs::read_to_string(workspace.join("test.txt")).unwrap(),
            "continued"
        );

        let chats = runtime.list_chats().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].branch.as_deref(), branch);
        assert_eq!(chats[0].turns[0].team_id, first_team);
        assert_eq!(chats[0].turns[1].team_id, second_team);
        assert_eq!(
            chats[0].turns[1].parent_run_id.as_deref(),
            Some(first_run.as_str())
        );
        assert!(chats[0].turns[1].ready_for_continuation);
        assert!(
            runtime
                .events(&second_run, 0)
                .unwrap()
                .iter()
                .any(|event| event.event_type == "agent.progress")
        );
    }
}

#[tokio::test]
async fn workspace_lease_rejects_overlapping_folders_and_confirmation_tracks_exact_files() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, config, team, _) = setup(temp.path());
    let folder = temp.path().join("project");
    let nested = folder.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let alias = temp.path().join("alias");
    symlink(&nested, &alias).unwrap();

    let mut first = message(&team, "first");
    first.folder = Some(folder.clone());
    let submission = runtime.submit_chat_turn(first).await.unwrap();
    let (chat, first_run) = accepted(submission.result);
    assert!(
        Runtime::open(config)
            .unwrap()
            .recover_chat_runs()
            .unwrap()
            .is_empty()
    );
    let mut overlapping = message(&team, "start an overlapping chat");
    overlapping.folder = Some(alias);
    let error = runtime.submit_chat_turn(overlapping).await.err().unwrap();
    assert!(error.to_string().contains("overlapping workspace"));
    runtime
        .run_chat_to_terminal(submission.prepared.unwrap())
        .await
        .unwrap();

    fs::write(folder.join("manual.txt"), "first edit").unwrap();
    let mut continuation = message(&team, "follow-up");
    continuation.chat_id = Some(chat);
    continuation.parent_run_id = Some(first_run);
    let retry = serde_json::to_value(&continuation).unwrap();
    let response = runtime.submit_chat_turn(continuation).await.unwrap();
    let ChatSubmitResult::ConfirmationRequired { confirmation, .. } = response.result else {
        panic!("external edits must require confirmation");
    };
    fs::write(folder.join("manual.txt"), "another edit").unwrap();
    let mut continuation: ChatTurnRequest = serde_json::from_value(retry).unwrap();
    continuation.confirmation = Some(confirmation.clone());
    let renewed = runtime.submit_chat_turn(continuation).await.unwrap();
    let ChatSubmitResult::ConfirmationRequired {
        confirmation: renewed,
        ..
    } = renewed.result
    else {
        panic!("old confirmation must not apply to newer edits");
    };
    assert_ne!(confirmation, renewed);
    assert_eq!(runtime.list_chats().unwrap()[0].turns.len(), 1);
}

#[tokio::test]
async fn a_cancelled_turn_releases_its_directory_and_requires_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, _, team, _) = setup(temp.path());
    let folder = temp.path().join("project");
    fs::create_dir(&folder).unwrap();
    let mut first = message(&team, "wait for cancellation");
    first.folder = Some(folder.clone());
    let submission = runtime.submit_chat_turn(first).await.unwrap();
    let (chat, run_id) = accepted(submission.result);
    let worker = runtime.clone();
    let prepared = submission.prepared.unwrap();
    let task = tokio::spawn(async move { worker.run_chat_to_terminal(prepared).await });
    let started = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !folder.join("waiting").exists() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let cancel = runtime.cancel(&run_id).await;
    started.unwrap();
    cancel.unwrap();
    assert!(task.await.unwrap().is_err());
    let status = runtime.list_chats().unwrap();
    assert_eq!(status[0].turns[0].state, "cancelled");
    assert!(status[0].turns[0].ready_for_continuation);
    assert!(folder.join("previous.txt").exists());

    let mut next = message(&team, "continue after cancellation");
    next.chat_id = Some(chat);
    next.parent_run_id = Some(run_id);
    let retry = serde_json::to_value(&next).unwrap();
    let submission = runtime.submit_chat_turn(next).await.unwrap();
    let ChatSubmitResult::ConfirmationRequired { confirmation, .. } = submission.result else {
        panic!("cancelled turns must ask for confirmation");
    };
    let mut next: ChatTurnRequest = serde_json::from_value(retry).unwrap();
    next.confirmation = Some(confirmation);
    let submission = runtime.submit_chat_turn(next).await.unwrap();
    runtime
        .run_chat_to_terminal(submission.prepared.unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn routed_team_requires_its_own_model_before_creating_a_chat() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, _, _, _) = setup(temp.path());
    let graph: TeamGraph = serde_json::from_value(json!({
        "mode":"routed","nodes":[{"capability":"coder","x":0,"y":0}],"edges":[]
    }))
    .unwrap();
    let team = runtime
        .team_service()
        .create("Dynamic Team", &graph)
        .unwrap();
    let folder = temp.path().join("workspace");
    fs::create_dir(&folder).unwrap();
    let mut input = message(&team.id, "Add tests");
    input.folder = Some(folder);

    let error = match runtime.submit_chat_turn(input).await {
        Err(error) => error,
        Ok(_) => panic!("accepted a routed task without a configured routing model"),
    };
    assert!(
        error
            .to_string()
            .contains("Configure the Archmage routing model")
    );
    assert!(runtime.list_chats().unwrap().is_empty());
    assert!(runtime.list_runs().unwrap().is_empty());
}

#[tokio::test]
async fn deleting_a_chat_hides_its_runs_and_preserves_the_project_and_workspace() {
    let temp = tempfile::tempdir().unwrap();
    let (runtime, config, team, _) = setup(temp.path());
    let folder = temp.path().join("workspace");
    fs::create_dir(&folder).unwrap();
    let project = runtime.create_project("My project", &folder).unwrap();
    let mut request = message(&team, "first task");
    request.project_id = Some(project.id.clone());
    let submission = runtime.submit_chat_turn(request.clone()).await.unwrap();
    let (chat, run) = accepted(submission.result);
    assert!(runtime.delete_chat(&chat).is_err());
    runtime
        .run_chat_to_terminal(submission.prepared.unwrap())
        .await
        .unwrap();
    assert!(folder.join("previous.txt").exists());

    runtime.delete_chat(&chat).unwrap();
    runtime.delete_chat(&chat).unwrap();
    let reopened = Runtime::open(config).unwrap();
    assert!(reopened.list_chats().unwrap().is_empty());
    assert!(
        reopened
            .list_runs()
            .unwrap()
            .iter()
            .all(|item| item.id != run)
    );
    assert_eq!(reopened.list_projects().unwrap()[0].id, project.id);
    assert!(folder.join("previous.txt").exists());
    assert!(reopened.submit_chat_turn(request).await.is_err());
    let mut follow_up = message(&team, "follow-up");
    follow_up.chat_id = Some(chat);
    follow_up.parent_run_id = Some(run);
    assert!(reopened.submit_chat_turn(follow_up).await.is_err());
}
