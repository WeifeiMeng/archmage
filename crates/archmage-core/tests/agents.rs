use archmage_core::{
    agent::{AgentInstanceInput, AgentService, ConnectionState, ProviderKind},
    capability::{
        CapabilityConfigurationInput, CapabilityGuidance, CapabilityIcon, CapabilityService,
        CustomCapabilityInput, WorkspaceAccess,
    },
    config::Config,
    store::Store,
    team::{TeamGraph, TeamMode, TeamNode},
};

#[test]
fn custom_capability_creation_persists_the_key_and_blank_configuration() {
    let (temp, _store) = fixture_store();
    let service = CapabilityService::new(temp.path().to_owned());
    let input: CustomCapabilityInput = serde_json::from_value(serde_json::json!({
        "displayName": "  Researcher  ",
        "description": "Gather evidence",
        "agentInstanceId": "codex-default"
    }))
    .unwrap();
    assert!(
        service
            .create(&CustomCapabilityInput {
                description: "  ".into(),
                ..input.clone()
            })
            .is_err()
    );
    let created = service.create(&input).unwrap();
    assert!(created.key.starts_with("custom-"));
    assert_eq!(created.display_name, "Researcher");
    assert_eq!(created.description, "Gather evidence");
    assert_eq!(created.revision, 0);
    assert_eq!(created.workspace_access, Some(WorkspaceAccess::ReadOnly));
    assert!(created.extra_instructions.is_empty());
    assert!(created.skills.is_empty());
    assert!(created.tools.is_empty());
    let persisted = service.snapshot().unwrap().configurations;
    assert_eq!(persisted.len(), 5);
    assert_eq!(persisted[0].workspace_access, None);
    assert_eq!(persisted[4], created);

    let mut store = Store::open(&temp.path().join("archmage.db")).unwrap();
    let mut graph = TeamGraph::builtin();
    graph.mode = TeamMode::Routed;
    graph.edges.clear();
    graph.nodes.push(TeamNode {
        capability: created.key.clone(),
        x: 100,
        y: 300,
    });
    let saved = store.create_team("Research team", &graph).unwrap();
    assert_eq!(store.team(&saved.id).unwrap().graph, graph);
    let flow = serde_json::json!({
        "nodes": [
            {"capability": "coder", "x": 0, "y": 0},
            {"capability": created.key, "x": 1, "y": 1}
        ],
        "edges": [{"from": "coder", "to": created.key}],
        "mode": "flow",
        "entry": "coder",
        "terminal": created.key
    });
    let flow_graph = serde_json::from_value(flow).unwrap();
    assert!(store.create_team("Fixed team", &flow_graph).is_err());
}

#[test]
fn custom_capability_edit_preserves_the_binding_and_checks_revision() {
    let (temp, mut store) = fixture_store();
    let mut agent = AgentInstanceInput {
        id: "custom-agent".into(),
        provider_kind: ProviderKind::Codex,
        display_name: "Research Agent".into(),
        executable_path: None,
        provider_route: None,
        model: None,
        agent_name: None,
        provider_config: serde_json::json!({}),
        enabled: false,
    };
    store.save_agent_instance(&agent).unwrap();
    let service = CapabilityService::new(temp.path().to_owned());
    let input = CustomCapabilityInput {
        display_name: "Researcher".into(),
        description: "Gather and verify evidence".into(),
        icon: Some(CapabilityIcon::Search),
        agent_instance_id: agent.id.clone(),
        workspace_access: WorkspaceAccess::ReadOnly,
    };
    assert!(service.create(&input).is_err());
    agent.enabled = true;
    store.save_agent_instance(&agent).unwrap();
    let created = service.create(&input).unwrap();
    assert!(store.capability_bindings().unwrap().iter().any(|binding| {
        binding.capability == created.key && binding.agent_instance_id == agent.id
    }));
    agent.enabled = false;
    assert!(store.save_agent_instance(&agent).is_err());
    assert!(store.delete_agent_instance(&agent.id).is_err());

    let edit = CapabilityConfigurationInput {
        key: created.key.clone(),
        display_name: "Research Lead".into(),
        icon: None,
        description: "Gather and verify evidence".into(),
        extra_instructions: "Keep source links".into(),
        skills: Vec::new(),
        tools: Vec::new(),
        agent_instance_id: agent.id,
        revision: created.revision,
    };
    let saved = service
        .save_with_workspace_access(&edit, Some(WorkspaceAccess::WorkspaceWrite))
        .unwrap()
        .configurations
        .into_iter()
        .find(|configuration| configuration.key == created.key)
        .unwrap();
    assert_eq!(
        saved.workspace_access,
        Some(WorkspaceAccess::WorkspaceWrite)
    );
    assert_eq!(saved.extra_instructions, edit.extra_instructions);
    assert_eq!(saved.icon, CapabilityIcon::Search);
    assert_eq!(saved.revision, 1);
    assert!(service.save(&edit).is_err());
    let still_writable = service
        .save(&CapabilityConfigurationInput {
            revision: saved.revision,
            ..edit
        })
        .unwrap()
        .configurations
        .into_iter()
        .find(|configuration| configuration.key == created.key)
        .unwrap();
    assert_eq!(
        still_writable.workspace_access,
        Some(WorkspaceAccess::WorkspaceWrite)
    );
}

#[test]
fn qoder_instances_are_supported_and_persist_explicit_configuration() {
    let (_temp, mut store) = fixture_store();
    assert_eq!(
        "qoder".parse::<ProviderKind>().unwrap(),
        ProviderKind::Qoder
    );
    assert!(ProviderKind::Qoder.supported());
    store
        .save_agent_instance(&AgentInstanceInput {
            id: "qoder-local".into(),
            provider_kind: ProviderKind::Qoder,
            display_name: "Qoder Local".into(),
            executable_path: Some("/opt/qoder/bin/qoder".into()),
            provider_route: None,
            model: Some("performance".into()),
            agent_name: Some("archmage-coder".into()),
            provider_config: serde_json::json!({"mcpServers": []}),
            enabled: true,
        })
        .unwrap();
    let instance = store.agent_instance("qoder-local").unwrap();
    assert_eq!(instance.provider_kind, ProviderKind::Qoder);
    assert_eq!(instance.agent_name.as_deref(), Some("archmage-coder"));
    assert_eq!(
        instance.provider_config,
        serde_json::json!({"mcpServers": []})
    );
}

#[test]
fn capability_config_is_seeded_and_saved_with_revision_guard() {
    let (_temp, mut store) = fixture_store();
    let configs = store.capability_configurations().unwrap();
    assert_eq!(configs.len(), 4);
    assert_eq!(configs[0].key, "designer");
    assert_eq!(configs[0].agent_instance_id, "codex-default");
    assert_eq!(
        serde_json::to_value(&configs[0]).unwrap()["icon"],
        "default"
    );

    let input = CapabilityConfigurationInput {
        key: "designer".into(),
        display_name: "Product Designer".into(),
        icon: Some(CapabilityIcon::Compass),
        description: "Plan the change".into(),
        extra_instructions: "  Prefer concise designs\n".into(),
        skills: vec![CapabilityGuidance {
            name: "brainstorming".into(),
            purpose: "Explore alternatives before design".into(),
        }],
        tools: vec![CapabilityGuidance {
            name: "web_search".into(),
            purpose: "Research uncertain facts".into(),
        }],
        agent_instance_id: "codex-default".into(),
        revision: configs[0].revision,
    };
    store.save_capability_configuration(&input).unwrap();
    let saved = &store.capability_configurations().unwrap()[0];
    assert_eq!(saved.display_name, "Product Designer");
    assert_eq!(saved.icon, CapabilityIcon::Compass);
    assert_eq!(saved.extra_instructions, "  Prefer concise designs\n");
    assert_eq!(saved.skills, input.skills);
    assert_eq!(saved.tools, input.tools);
    assert_eq!(saved.revision, input.revision + 1);
    assert!(store.save_capability_configuration(&input).is_err());
    assert!(
        store
            .save_capability_configuration(&CapabilityConfigurationInput {
                key: "unknown".into(),
                ..input.clone()
            })
            .is_err()
    );
    let mut legacy_input = serde_json::to_value(&input).unwrap();
    legacy_input.as_object_mut().unwrap().remove("icon");
    legacy_input["revision"] = saved.revision.into();
    let legacy_input: CapabilityConfigurationInput = serde_json::from_value(legacy_input).unwrap();
    store.save_capability_configuration(&legacy_input).unwrap();
    assert_eq!(
        store.capability_configurations().unwrap()[0].icon,
        CapabilityIcon::Compass
    );
    let reset = CapabilityConfigurationInput {
        icon: Some(CapabilityIcon::Default),
        revision: saved.revision + 1,
        ..input
    };
    store.save_capability_configuration(&reset).unwrap();
    assert_eq!(
        store.capability_configurations().unwrap()[0].icon,
        CapabilityIcon::Default
    );
}

#[test]
fn capability_configuration_can_bind_to_deepseek_harness() {
    let (_temp, mut store) = fixture_store();
    store
        .save_agent_instance(&AgentInstanceInput {
            id: "dsh-work".into(),
            provider_kind: ProviderKind::DeepseekHarness,
            display_name: "DeepSeek Harness".into(),
            executable_path: Some("/opt/dsh/bin/python".into()),
            provider_route: Some("deepseek-official".into()),
            model: Some("deepseek-v4-flash".into()),
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();
    let current = store.capability_configurations().unwrap().remove(0);

    store
        .save_capability_configuration(&CapabilityConfigurationInput {
            key: current.key,
            display_name: current.display_name,
            icon: None,
            description: current.description,
            extra_instructions: current.extra_instructions,
            skills: current.skills,
            tools: current.tools,
            agent_instance_id: "dsh-work".into(),
            revision: current.revision,
        })
        .unwrap();

    assert_eq!(
        store.capability_configurations().unwrap()[0].agent_instance_id,
        "dsh-work"
    );
}

#[test]
fn capability_guidance_rejects_duplicate_names_and_blank_purposes() {
    let (_temp, mut store) = fixture_store();
    let current = store.capability_configurations().unwrap().remove(0);
    let mut input = CapabilityConfigurationInput {
        key: current.key,
        display_name: current.display_name,
        icon: None,
        description: current.description,
        extra_instructions: String::new(),
        skills: vec![
            CapabilityGuidance {
                name: "brainstorming".into(),
                purpose: "Explore ideas".into(),
            },
            CapabilityGuidance {
                name: "Brainstorming".into(),
                purpose: "Duplicate".into(),
            },
        ],
        tools: vec![],
        agent_instance_id: current.agent_instance_id,
        revision: current.revision,
    };
    assert!(store.save_capability_configuration(&input).is_err());
    input.skills.pop();
    input.skills[0].purpose = "  ".into();
    assert!(store.save_capability_configuration(&input).is_err());
}

#[test]
fn capability_snapshot_exposes_fixed_execution_and_handoff_edges() {
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let snapshot = CapabilityService::new(config.data_root).snapshot().unwrap();
    assert_eq!(snapshot.configurations.len(), 4);
    assert_eq!(
        snapshot
            .edges
            .iter()
            .filter(|edge| edge.kind == "execution")
            .count(),
        3
    );
    assert_eq!(
        snapshot
            .edges
            .iter()
            .filter(|edge| edge.kind == "context")
            .count(),
        3
    );
    assert!(
        snapshot
            .edges
            .iter()
            .any(|edge| edge.from == "designer" && edge.to == "reviewer" && edge.kind == "context")
    );
}

#[test]
fn legacy_binding_update_invalidates_stale_capability_editor() {
    let (_temp, mut store) = fixture_store();
    let before = store.capability_configurations().unwrap()[0].revision;
    store.bind_capability("designer", "codex-default").unwrap();
    assert_eq!(
        store.capability_configurations().unwrap()[0].revision,
        before + 1
    );
}

#[test]
fn schema_eight_upgrade_keeps_existing_agent_bindings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("archmage.db");
    drop(Store::open(&path).unwrap());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP TABLE chat_turns; DROP TABLE chats; DROP TABLE projects; DROP TABLE flow_deliveries; DROP TABLE consultation_processes; DROP TABLE revision_feedback; DROP TABLE consultations; DROP TABLE teams; DROP TABLE capability_configurations; DROP TABLE custom_capabilities; DELETE FROM schema_migrations WHERE version >= 9;",
        )
        .unwrap();
    let upgraded = Store::open(&path).unwrap();
    assert_eq!(upgraded.schema_version().unwrap(), 24);
    assert_eq!(upgraded.capability_configurations().unwrap().len(), 4);
    assert_eq!(
        upgraded.capability_bindings().unwrap()[0].agent_instance_id,
        "codex-default"
    );
    assert_eq!(upgraded.agent_instances().unwrap().len(), 1);
    let db = rusqlite::Connection::open(&path).unwrap();
    let provider_route_columns = db
        .prepare("PRAGMA table_info(agent_instances)")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert!(
        provider_route_columns
            .iter()
            .any(|name| name == "provider_route")
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='provider_sessions'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap(),
        0
    );
}

fn fixture_store() -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("archmage.db")).unwrap();
    (temp, store)
}

#[test]
fn seeds_only_codex_and_keeps_builtin_capabilities_on_codex() {
    let (_temp, store) = fixture_store();
    let snapshot = store.agent_management_snapshot().unwrap();

    assert_eq!(snapshot.instances.len(), 1);
    assert!(snapshot.instances.iter().any(|instance| {
        instance.id == "codex-default" && instance.provider_kind == ProviderKind::Codex
    }));
    assert_eq!(snapshot.bindings.len(), 4);
    assert!(
        snapshot
            .bindings
            .iter()
            .all(|binding| binding.agent_instance_id == "codex-default")
    );
}

#[test]
fn deepseek_harness_requires_provider_route_and_model() {
    let base = AgentInstanceInput {
        id: "dsh".into(),
        provider_kind: ProviderKind::DeepseekHarness,
        display_name: "DeepSeek Harness".into(),
        executable_path: None,
        provider_route: None,
        model: None,
        agent_name: None,
        provider_config: serde_json::json!({}),
        enabled: true,
    };
    assert!(base.validate().is_err());
    assert!(
        AgentInstanceInput {
            provider_route: Some("deepseek-official".into()),
            ..base.clone()
        }
        .validate()
        .is_err()
    );
    assert!(
        AgentInstanceInput {
            provider_route: Some("deepseek-official".into()),
            model: Some("deepseek-v4".into()),
            ..base
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn stores_multiple_codex_instances_with_stable_ids() {
    let (_temp, mut store) = fixture_store();
    store
        .save_agent_instance(&AgentInstanceInput {
            id: "codex-work".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Codex Work".into(),
            executable_path: Some("/opt/codex/bin/codex".into()),
            provider_route: None,
            model: Some("gpt-5.4".into()),
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let instances = store.agent_instances().unwrap();
    assert_eq!(instances.len(), 2);
    assert!(instances.iter().any(|instance| instance.id == "codex-work"));
}

#[test]
fn changing_execution_config_invalidates_verification() {
    let (_temp, mut store) = fixture_store();
    store
        .record_agent_ready("codex-default", "codex 1.2.3", "thread-1")
        .unwrap();
    let verified = store.agent_instance("codex-default").unwrap();
    assert_eq!(verified.connection_state, ConnectionState::Ready);

    store
        .save_agent_instance(&AgentInstanceInput {
            id: "codex-default".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Codex".into(),
            executable_path: Some("/opt/codex/bin/codex".into()),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let changed = store.agent_instance("codex-default").unwrap();
    assert_eq!(changed.connection_state, ConnectionState::Unverified);
    assert_eq!(changed.discovered_version, None);
    assert_eq!(changed.verification_thread_id, None);
}

#[test]
fn bound_instance_cannot_be_disabled_or_deleted() {
    let (_temp, mut store) = fixture_store();
    let disabled = AgentInstanceInput {
        id: "codex-default".into(),
        provider_kind: ProviderKind::Codex,
        display_name: "Codex".into(),
        executable_path: None,
        provider_route: None,
        model: None,
        agent_name: None,
        provider_config: serde_json::json!({}),
        enabled: false,
    };
    assert!(store.save_agent_instance(&disabled).is_err());
    assert!(store.delete_agent_instance("codex-default").is_err());
    store
        .save_agent_instance(&AgentInstanceInput {
            id: "codex-extra".into(),
            display_name: "Extra".into(),
            enabled: true,
            ..disabled
        })
        .unwrap();
    store.delete_agent_instance("codex-extra").unwrap();
    assert!(store.agent_instance("codex-extra").is_err());
}

#[test]
fn rediscovering_same_version_preserves_successful_verification() {
    let (_temp, mut store) = fixture_store();
    store
        .record_agent_ready("codex-default", "codex 1.2.3", "thread-1")
        .unwrap();
    store
        .record_agent_discovered("codex-default", "codex 1.2.3")
        .unwrap();
    let instance = store.agent_instance("codex-default").unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Ready);
    assert_eq!(instance.verification_thread_id.as_deref(), Some("thread-1"));
    store
        .record_agent_discovered("codex-default", "codex 2.0.0")
        .unwrap();
    assert_eq!(
        store
            .agent_instance("codex-default")
            .unwrap()
            .connection_state,
        ConnectionState::Unverified
    );
}

#[test]
fn failed_cli_discovery_does_not_record_an_online_verification_time() {
    let (_temp, mut store) = fixture_store();
    store
        .record_agent_discovery_failed("codex-default")
        .unwrap();
    let instance = store.agent_instance("codex-default").unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Failed);
    assert!(instance.last_verified_at.is_none());
    assert!(instance.discovered_version.is_none());
}

#[test]
fn renaming_a_failed_instance_preserves_its_failure_message() {
    let (_temp, mut store) = fixture_store();
    store
        .record_agent_failed("codex-default", "Codex connection verification failed")
        .unwrap();
    store
        .save_agent_instance(&AgentInstanceInput {
            id: "codex-default".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Renamed".into(),
            executable_path: None,
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();
    let instance = store.agent_instance("codex-default").unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Failed);
    assert_eq!(
        instance.last_error.as_deref(),
        Some("Codex connection verification failed")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn stale_verification_cannot_mark_a_changed_model_ready() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    let binary = temp.path().join("codex-test");
    let marker = temp.path().join("probe-started");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex 1.2.3'; exit 0; fi\nif [ \"$1\" = \"exec\" ] && [ \"$2\" = \"--help\" ]; then echo '--cd --sandbox --json --output-schema --output-last-message'; exit 0; fi\noutput=''\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in --output-last-message) output=\"$2\"; shift 2;; *) shift;; esac\ndone\ntouch '{}'\nsleep 1\nprintf '{{\"ok\":true}}' > \"$output\"\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"thread-test\"}}' '{{\"type\":\"turn.completed\"}}'\n",
        marker.display()
    );
    std::fs::write(&binary, script).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    service
        .save(&AgentInstanceInput {
            id: "codex-race".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Race".into(),
            executable_path: Some(binary.clone()),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();
    let pending = tokio::spawn({
        let service = service.clone();
        async move { service.verify("codex-race").await.unwrap() }
    });
    for _ in 0..200 {
        if marker.exists() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(marker.exists(), "verification did not begin");
    service
        .save(&AgentInstanceInput {
            id: "codex-race".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Race".into(),
            executable_path: Some(binary),
            provider_route: None,
            model: Some("new-model".into()),
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();
    pending.await.unwrap();
    let instance = service
        .snapshot()
        .unwrap()
        .instances
        .into_iter()
        .find(|item| item.id == "codex-race")
        .unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Unverified);
    assert_eq!(instance.model.as_deref(), Some("new-model"));
}

#[tokio::test]
async fn verification_failure_is_persisted_as_safe_state() {
    let temp = tempfile::tempdir().unwrap();
    let data_root = temp.path().join("data");
    let config = Config::resolve(Some(&data_root), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    service
        .save(&AgentInstanceInput {
            id: "codex-broken".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Broken Codex".into(),
            executable_path: Some(temp.path().join("missing-codex")),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let snapshot = service.verify("codex-broken").await.unwrap();
    let instance = snapshot
        .instances
        .iter()
        .find(|instance| instance.id == "codex-broken")
        .unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Failed);
    assert_eq!(
        instance.last_error.as_deref(),
        Some("Codex executable inspection failed")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn discovery_does_not_claim_online_verification() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    let binary = temp.path().join("codex-test");
    std::fs::write(&binary, "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex 1.2.3'; else echo '--cd --sandbox --json --output-schema --output-last-message'; fi\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    service
        .save(&AgentInstanceInput {
            id: "codex-discovery".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Discovery".into(),
            executable_path: Some(binary),
            provider_route: None,
            model: None,
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let snapshot = service.discover("codex-discovery").await.unwrap();
    let instance = snapshot
        .instances
        .iter()
        .find(|item| item.id == "codex-discovery")
        .unwrap();
    assert_eq!(instance.discovered_version.as_deref(), Some("codex 1.2.3"));
    assert_eq!(instance.connection_state, ConnectionState::Unverified);
    assert!(instance.last_verified_at.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn configured_model_is_used_for_real_agent_verification() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    let binary = temp.path().join("codex-test");
    std::fs::write(&binary, "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'codex 1.2.3'; exit 0; fi\nif [ \"$1\" = \"exec\" ] && [ \"$2\" = \"--help\" ]; then echo '--cd --sandbox --json --output-schema --output-last-message'; exit 0; fi\nmodel=''\noutput=''\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    --model) model=\"$2\"; shift 2;;\n    --output-last-message) output=\"$2\"; shift 2;;\n    *) shift;;\n  esac\ndone\n[ \"$model\" = 'test-model' ] || exit 7\nprintf '{\"ok\":true}' > \"$output\"\nprintf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"thread-test\"}' '{\"type\":\"turn.completed\"}'\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    service
        .save(&AgentInstanceInput {
            id: "codex-model".into(),
            provider_kind: ProviderKind::Codex,
            display_name: "Model".into(),
            executable_path: Some(binary),
            provider_route: None,
            model: Some("test-model".into()),
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let snapshot = service.verify("codex-model").await.unwrap();
    let instance = snapshot
        .instances
        .iter()
        .find(|item| item.id == "codex-model")
        .unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Ready);
    assert_eq!(
        instance.verification_thread_id.as_deref(),
        Some("thread-test")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn deepseek_harness_can_be_discovered_and_verified() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    let binary = temp.path().join("python-test");
    let fake_sdk = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/deepseek_harness_sdk");
    let sdk_log = temp.path().join("sdk.jsonl");
    std::fs::write(
        &binary,
        format!(
            "#!/bin/sh\nexport PYTHONPATH='{}'\nexport FAKE_DSH_LOG='{}'\nexport PYTHONDONTWRITEBYTECODE=1\nexec python3 \"$@\"\n",
            fake_sdk.display(),
            sdk_log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    service
        .save(&AgentInstanceInput {
            id: "dsh-local".into(),
            provider_kind: ProviderKind::DeepseekHarness,
            display_name: "DeepSeek Harness Local".into(),
            executable_path: Some(binary),
            provider_route: Some("deepseek-official".into()),
            model: Some("deepseek-v4-flash".into()),
            agent_name: None,
            provider_config: serde_json::json!({}),
            enabled: true,
        })
        .unwrap();

    let discovered = service.discover("dsh-local").await.unwrap();
    let instance = discovered
        .instances
        .iter()
        .find(|item| item.id == "dsh-local")
        .unwrap();
    assert_eq!(
        instance.discovered_version.as_deref(),
        Some("SDK 0.1.0 / runtime 0.1.0")
    );
    assert_eq!(instance.connection_state, ConnectionState::Unverified);

    let verified = service.verify("dsh-local").await.unwrap();
    let instance = verified
        .instances
        .iter()
        .find(|item| item.id == "dsh-local")
        .unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Ready);
    assert!(
        instance
            .verification_thread_id
            .as_deref()
            .is_some_and(|id| id.starts_with("archmage-probe-"))
    );
    let events = std::fs::read_to_string(sdk_log).unwrap();
    assert!(events.contains("\"provider\":\"deepseek-official\""));
    assert!(events.contains("\"model\":\"deepseek-v4-flash\""));
    assert!(events.contains("\"event\":\"close\""));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn qoder_can_be_discovered_and_verified_over_acp() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let config = Config::resolve(Some(&temp.path().join("data")), None).unwrap();
    config.prepare().unwrap();
    let service = AgentService::new(config.data_root.clone());
    let binary = temp.path().join("qoder");
    std::fs::copy("tests/fixtures/fake_qoder_acp.py", &binary).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    service
        .save(&AgentInstanceInput {
            id: "qoder-local".into(),
            provider_kind: ProviderKind::Qoder,
            display_name: "Qoder Local".into(),
            executable_path: Some(binary),
            provider_route: None,
            model: Some("performance".into()),
            agent_name: Some("archmage-reviewer".into()),
            provider_config: serde_json::json!({"mcpServers": []}),
            enabled: true,
        })
        .unwrap();

    let discovered = service.discover("qoder-local").await.unwrap();
    let instance = discovered
        .instances
        .iter()
        .find(|item| item.id == "qoder-local")
        .unwrap();
    assert_eq!(instance.discovered_version.as_deref(), Some("1.2.3-test"));
    assert_eq!(instance.connection_state, ConnectionState::Unverified);

    let verified = service.verify("qoder-local").await.unwrap();
    let instance = verified
        .instances
        .iter()
        .find(|item| item.id == "qoder-local")
        .unwrap();
    assert_eq!(instance.connection_state, ConnectionState::Ready);
    assert_eq!(
        instance.verification_thread_id.as_deref(),
        Some("fake-session")
    );
}
