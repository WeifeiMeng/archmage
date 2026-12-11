use archmage_core::{
    process::ProcessIdentity,
    provider::progress::ProviderProgress,
    store::{AttemptOutcome, Store},
};
use serde_json::json;

fn setup() -> (tempfile::TempDir, Store, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("state.db")).unwrap();
    let run = store.create_run("health", &["design", "code"]).unwrap();
    store.start_run(&run, 0).unwrap();
    let node = store.nodes(&run).unwrap()[0].id.clone();
    store.ready_node(&node, 0).unwrap();
    (dir, store, run, node)
}

#[test]
fn migration_and_pragmas_survive_reopen() {
    let (dir, store, run, _) = setup();
    assert_eq!(store.schema_version().unwrap(), 24);
    drop(store);
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    assert_eq!(store.schema_version().unwrap(), 24);
    assert_eq!(store.run(&run).unwrap().state, "running");
    let db = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
    assert_eq!(
        db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
}

#[test]
fn schema_twenty_one_upgrade_preserves_builtin_capability_settings() {
    let (dir, store, _, _) = setup();
    drop(store);
    let path = dir.path().join("state.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP TABLE custom_capabilities;
         ALTER TABLE chats DROP COLUMN deleted_at;
         ALTER TABLE agent_instances DROP COLUMN credential_ref;
         ALTER TABLE agent_instances DROP COLUMN detected_path;
         ALTER TABLE agent_instances DROP COLUMN installation_source;
         DELETE FROM schema_migrations WHERE version>=22;
         UPDATE capability_configurations SET display_name='My Designer',icon='compass',revision=3
         WHERE key='designer';",
    )
    .unwrap();
    drop(db);

    let upgraded = Store::open(&path).unwrap();
    assert_eq!(upgraded.schema_version().unwrap(), 24);
    let configurations = upgraded.capability_configurations().unwrap();
    assert_eq!(configurations.len(), 4);
    assert_eq!(configurations[0].display_name, "My Designer");
    assert_eq!(
        configurations[0].icon,
        archmage_core::capability::CapabilityIcon::Compass
    );
    assert_eq!(configurations[0].revision, 3);
    assert_eq!(configurations[0].workspace_access, None);
}

#[test]
fn schema_sixteen_upgrades_to_qoder_without_losing_bindings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("schema-16.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/0001_initial.sql"),
        include_str!("../migrations/0002_workspaces.sql"),
        include_str!("../migrations/0003_ownership.sql"),
        include_str!("../migrations/0004_contexts.sql"),
        include_str!("../migrations/0005_checks.sql"),
        include_str!("../migrations/0006_runtime.sql"),
        include_str!("../migrations/0007_control.sql"),
        include_str!("../migrations/0008_agents.sql"),
        include_str!("../migrations/0009_capabilities.sql"),
        include_str!("../migrations/0010_teams.sql"),
        include_str!("../migrations/0011_consultations.sql"),
        include_str!("../migrations/0012_consultation_provenance.sql"),
        include_str!("../migrations/0013_capability_guidance.sql"),
        include_str!("../migrations/0014_flow_deliveries.sql"),
        include_str!("../migrations/0015_flow_terminal_states.sql"),
        include_str!("../migrations/0016_deepseek_harness.sql"),
    ] {
        conn.execute_batch(migration).unwrap();
    }
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM capability_bindings", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        4
    );
    drop(conn);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 24);
    assert_eq!(store.capability_bindings().unwrap().len(), 4);
    assert!(
        store
            .agent_management_snapshot()
            .unwrap()
            .adapters
            .iter()
            .any(|adapter| adapter.kind.to_string() == "qoder" && adapter.supported)
    );
}

#[test]
fn schema_thirteen_upgrades_without_losing_runs() {
    let (dir, store, run, _) = setup();
    drop(store);
    let path = dir.path().join("state.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE capability_configurations DROP COLUMN icon; DROP TABLE chat_turns; DROP TABLE chats; DROP TABLE projects; DROP TABLE flow_deliveries; DROP TABLE custom_capabilities; DELETE FROM schema_migrations WHERE version >= 14;",
        )
        .unwrap();
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 24);
    assert_eq!(reopened.run(&run).unwrap().state, "running");
    assert!(reopened.flow_deliveries(&run).unwrap().is_empty());
}

#[test]
fn schema_fourteen_upgrades_flow_delivery_states() {
    let (dir, store, run, _) = setup();
    drop(store);
    let path = dir.path().join("state.db");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "ALTER TABLE capability_configurations DROP COLUMN icon; DROP TABLE chat_turns; DROP TABLE chats; DROP TABLE projects; DROP TABLE flow_deliveries; DROP TABLE custom_capabilities; DELETE FROM schema_migrations WHERE version >= 14;",
    )
    .unwrap();
    db.execute_batch(include_str!("../migrations/0014_flow_deliveries.sql"))
        .unwrap();
    db.execute("INSERT INTO flow_deliveries(id,run_id,sequence,target_key,state) VALUES('legacy-delivery',?1,1,'design','queued')", [&run]).unwrap();
    drop(db);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.schema_version().unwrap(), 24);
    assert_eq!(reopened.run(&run).unwrap().state, "running");
    assert_eq!(
        reopened.flow_deliveries(&run).unwrap()[0].id,
        "legacy-delivery"
    );
}

#[test]
fn simultaneous_claim_has_one_winner() {
    let (dir, _store, _, node) = setup();
    let gate = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let path = dir.path().join("state.db");
            let node = node.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&path).unwrap();
                gate.wait();
                store.begin_attempt(&node, 1).is_ok()
            })
        })
        .collect();
    assert_eq!(
        handles
            .into_iter()
            .filter(|h| h.thread().id() != std::thread::current().id())
            .map(|h| usize::from(h.join().unwrap()))
            .sum::<usize>(),
        1
    );
}

#[test]
fn store_enforces_foreign_keys_and_full_durability() {
    let (_dir, store, _, _) = setup();
    let health = store.health().unwrap();
    assert!(health.foreign_keys);
    assert_eq!(health.synchronous, 2);
    assert_eq!(health.journal_mode, "wal");
    assert_eq!(health.busy_timeout_ms, 5000);
}

#[test]
fn agent_progress_is_owned_ordered_and_rejects_stale_generation() {
    let (_dir, mut store, run, node) = setup();
    let attempt = store.begin_attempt(&node, 1).unwrap();
    let generation = store.claim_run_owner(&run).unwrap();
    store
        .attach_attempt_process(
            &attempt.id,
            0,
            generation,
            &ProcessIdentity {
                pid: 123,
                pgid: 123,
                started: "progress-process".into(),
            },
        )
        .unwrap();

    store
        .record_agent_progress(
            &attempt.id,
            generation,
            &ProviderProgress::message("Agent message", "Checking tests"),
        )
        .unwrap();
    let event = store
        .events(&run, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "agent.progress")
        .unwrap();
    assert_eq!(event.node_id.as_deref(), Some(node.as_str()));
    assert_eq!(event.attempt_id.as_deref(), Some(attempt.id.as_str()));
    assert_eq!(event.payload["kind"], "message");
    assert_eq!(event.payload["text"], "Checking tests");

    let before = store.events(&run, 0).unwrap();
    assert!(
        store
            .record_agent_progress(
                &attempt.id,
                generation + 1,
                &ProviderProgress::message("Agent message", "stale"),
            )
            .is_err()
    );
    assert_eq!(store.events(&run, 0).unwrap(), before);
}

#[test]
fn agent_progress_bounds_every_persisted_provider_field() {
    let (_dir, mut store, run, node) = setup();
    let attempt = store.begin_attempt(&node, 1).unwrap();
    let generation = store.claim_run_owner(&run).unwrap();
    store
        .attach_attempt_process(
            &attempt.id,
            0,
            generation,
            &ProcessIdentity {
                pid: 124,
                pgid: 124,
                started: "bounded-progress".into(),
            },
        )
        .unwrap();
    let mut progress = ProviderProgress::message("L".repeat(4096), "T".repeat(64 * 1024));
    progress.status = Some("S".repeat(4096));
    for index in 0..32 {
        progress.metadata.insert(
            format!("{}-{index}", "K".repeat(512)),
            serde_json::Value::String("V".repeat(4096)),
        );
    }
    store
        .record_agent_progress(&attempt.id, generation, &progress)
        .unwrap();
    let payload = store
        .events(&run, 0)
        .unwrap()
        .into_iter()
        .find(|event| event.event_type == "agent.progress")
        .unwrap()
        .payload;
    assert!(payload["label"].as_str().unwrap().len() <= 256);
    assert!(payload["status"].as_str().unwrap().len() <= 128);
    assert!(payload["text"].as_str().unwrap().len() <= 16 * 1024);
    assert!(payload["metadata"].as_object().unwrap().len() <= 8);
    assert!(
        payload["metadata"]
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, value)| key.len() <= 64
                && value.as_str().is_none_or(|item| item.len() <= 256))
    );
}

#[test]
fn schema_eleven_upgrades_to_consultation_provenance() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("schema-11.db");
    let conn = rusqlite::Connection::open(&path).unwrap();
    for migration in [
        include_str!("../migrations/0001_initial.sql"),
        include_str!("../migrations/0002_workspaces.sql"),
        include_str!("../migrations/0003_ownership.sql"),
        include_str!("../migrations/0004_contexts.sql"),
        include_str!("../migrations/0005_checks.sql"),
        include_str!("../migrations/0006_runtime.sql"),
        include_str!("../migrations/0007_control.sql"),
        include_str!("../migrations/0008_agents.sql"),
        include_str!("../migrations/0009_capabilities.sql"),
        include_str!("../migrations/0010_teams.sql"),
        include_str!("../migrations/0011_consultations.sql"),
    ] {
        conn.execute_batch(migration).unwrap();
    }
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 24);
    assert!(
        store
            .active_consultation_processes("missing")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn foreign_key_failure_inside_transition_rolls_back() {
    let (dir, mut store, run, node) = setup();
    let conn = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
    conn.execute_batch("CREATE TRIGGER invalid_reference AFTER INSERT ON attempts BEGIN
        INSERT INTO node_runs(id,run_id,node_key,ordinal,state) VALUES('bad','missing','bad',99,'pending');
        END;").unwrap();
    let before = store.events(&run, 0).unwrap();
    assert!(store.begin_attempt(&node, 1).is_err());
    assert!(store.active_attempts().unwrap().is_empty());
    assert_eq!(store.events(&run, 0).unwrap(), before);
    assert_eq!(store.node(&node).unwrap().state, "ready");
}

#[test]
fn future_schema_is_rejected_without_rewriting_version() {
    let (dir, store, _, _) = setup();
    drop(store);
    let conn = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
    conn.execute("INSERT INTO schema_migrations(version) VALUES(999)", [])
        .unwrap();
    assert!(Store::open(&dir.path().join("state.db")).is_err());
    assert_eq!(
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        999
    );
}

#[test]
fn attempt_completion_and_event_are_exactly_once() {
    let (dir, mut store, run, node) = setup();
    let attempt = store.begin_attempt(&node, 1).unwrap();
    store.mark_running(&attempt.id, 0).unwrap();
    store
        .finish_attempt(&attempt.id, 1, AttemptOutcome::Failed("cli_failed".into()))
        .unwrap();
    let events = store.events(&run, 0).unwrap();
    assert!(
        store
            .finish_attempt(&attempt.id, 1, AttemptOutcome::Failed("cli_failed".into()))
            .is_err()
    );
    assert_eq!(store.events(&run, 0).unwrap(), events);
    assert_eq!(store.node(&node).unwrap().state, "failed");
    drop(store);
    let store = Store::open(&dir.path().join("state.db")).unwrap();
    assert_eq!(store.events(&run, 0).unwrap(), events);
    for (i, event) in events.iter().enumerate() {
        assert_eq!(event.sequence, i as i64 + 1);
    }
}

#[test]
fn failed_event_insert_rolls_back_state_and_revision() {
    let (dir, mut store, run, node) = setup();
    let db = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_event BEFORE INSERT ON events BEGIN SELECT RAISE(ABORT, 'injected'); END;").unwrap();
    let before = store.node(&node).unwrap();
    let count = store.events(&run, 0).unwrap().len();
    assert!(store.begin_attempt(&node, 1).is_err());
    assert_eq!(store.node(&node).unwrap(), before);
    assert_eq!(store.events(&run, 0).unwrap().len(), count);
    assert!(store.active_attempts().unwrap().is_empty());
}

#[test]
fn two_connections_only_one_can_claim_node() {
    let (dir, mut first, _, node) = setup();
    let mut second = Store::open(&dir.path().join("state.db")).unwrap();
    first.begin_attempt(&node, 1).unwrap();
    assert!(second.begin_attempt(&node, 1).is_err());
    assert_eq!(second.active_attempts().unwrap().len(), 1);
}

#[test]
fn invalid_create_is_atomic_and_active_query_is_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("state.db")).unwrap();
    assert!(store.create_run("goal", &["same", "same"]).is_err());
    let db = rusqlite::Connection::open(dir.path().join("state.db")).unwrap();
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM runs", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let run = store.create_run("goal", &["one"]).unwrap();
    store.start_run(&run, 0).unwrap();
    let node = store.nodes(&run).unwrap()[0].id.clone();
    store.ready_node(&node, 0).unwrap();
    let a = store.begin_attempt(&node, 1).unwrap();
    let events = store.events(&run, 0).unwrap();
    assert_eq!(store.active_attempts().unwrap()[0].id, a.id);
    assert_eq!(store.events(&run, 0).unwrap(), events);
}

#[test]
fn cancellation_is_idempotent_and_emits_one_request_and_terminal_event() {
    let (_dir, mut store, run, _) = setup();
    store.request_cancel(&run).unwrap();
    store.request_cancel(&run).unwrap();
    store.apply_cancel(&run).unwrap();
    store.apply_cancel(&run).unwrap();

    assert_eq!(store.run(&run).unwrap().state, "cancelled");
    let kinds = store
        .events(&run, 0)
        .unwrap()
        .into_iter()
        .map(|event| event.event_type)
        .collect::<Vec<_>>();
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| *kind == "cancel.requested")
            .count(),
        1
    );
    assert_eq!(
        kinds
            .iter()
            .filter(|kind| *kind == "workflow.cancelled")
            .count(),
        1
    );
}

#[test]
fn terminal_attempt_is_immutable_and_result_is_persisted() {
    let (_dir, mut store, run, node) = setup();
    let a = store.begin_attempt(&node, 1).unwrap();
    // A process which never started cannot complete successfully.
    assert!(
        store
            .finish_attempt(&a.id, 0, AttemptOutcome::Succeeded(json!({"ok":true})))
            .is_err()
    );
    store.mark_running(&a.id, 0).unwrap();
    store
        .finish_attempt(&a.id, 1, AttemptOutcome::Succeeded(json!({"ok":true})))
        .unwrap();
    assert_eq!(
        store.attempt(&a.id).unwrap().output,
        Some(json!({"ok":true}))
    );
    assert!(store.mark_running(&a.id, 2).is_err());
    assert_eq!(store.events(&run, 3).unwrap()[0].sequence, 4);
}
