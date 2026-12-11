use super::{Store, transitions::event};
use crate::{
    error::{Error, Result},
    routing::RoutingDecision,
};
use rusqlite::{Transaction, TransactionBehavior, params};
use serde_json::json;

pub(crate) struct RoutingArtifact {
    pub id: String,
    pub attempt: String,
    pub capability: String,
    pub output: serde_json::Value,
}

impl Store {
    pub(crate) fn routing_artifacts(&self, run: &str) -> Result<Vec<RoutingArtifact>> {
        let mut query = self.db.prepare(
            "SELECT a.result_artifact_id,a.id,d.target_key,a.output_json
             FROM flow_deliveries d JOIN attempts a ON a.id=d.attempt_id
             WHERE d.run_id=?1 AND d.state='completed' AND a.state='succeeded'
             ORDER BY d.sequence DESC",
        )?;
        Ok(query
            .query_map([run], |row| {
                Ok(RoutingArtifact {
                    id: row.get(0)?,
                    attempt: row.get(1)?,
                    capability: row.get(2)?,
                    output: super::parse_json(row.get::<_, String>(3)?, 3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Recover a claimed delivery only before an attempt was allocated.
    pub(crate) fn requeue_unstarted_routing_delivery(&mut self, run: &str) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE flow_deliveries SET state='queued'
             WHERE run_id=?1 AND state='running' AND attempt_id IS NULL
             AND NOT EXISTS(SELECT 1 FROM attempts a JOIN node_runs n ON n.id=a.node_run_id
                            WHERE n.run_id=?1 AND a.state IN ('starting','running'))",
            [run],
        )?;
        if changed > 0 {
            tx.execute("UPDATE node_runs SET state='pending',revision=revision+1 WHERE run_id=?1 AND state='ready'", [run])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn routing_can_resume(&self, run: &str) -> Result<bool> {
        Ok(!self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM flow_deliveries
             WHERE run_id=?1 AND state NOT IN ('queued','completed'))",
            [run],
            |row| row.get::<_, bool>(0),
        )?)
    }

    pub(crate) fn begin_routing(
        &mut self,
        run: &str,
        generation: i64,
        sequence: i64,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_routing_point(&tx, run, generation, sequence)?;
        event(
            &tx,
            run,
            "routing.started",
            None,
            None,
            json!({"sequence": sequence}),
        )?;
        tx.commit()?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn apply_routing_decision(
        &mut self,
        run: &str,
        generation: i64,
        sequence: i64,
        model_version: &str,
        inputs: &[&str],
        evidence: &[&RoutingArtifact],
        decision: &RoutingDecision,
    ) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_routing_point(&tx, run, generation, sequence)?;
        let chat: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_turns WHERE run_id=?1 AND released_at IS NULL)",
            [run],
            |row| row.get(0),
        )?;
        if !chat
            && matches!(
                decision,
                RoutingDecision::Answer { .. } | RoutingDecision::Clarify { .. }
            )
        {
            return Err(Error::Conflict);
        }
        let trigger: Option<String> = if sequence > 1 {
            Some(tx.query_row(
                "SELECT attempt_id FROM flow_deliveries WHERE run_id=?1 AND sequence=?2 AND state='completed'",
                params![run, sequence - 1], |row| row.get(0),
            )?)
        } else {
            None
        };
        let source = evidence.first().map(|item| item.attempt.as_str());
        event(
            &tx,
            run,
            "routing.decided",
            None,
            source,
            json!({"sequence": sequence, "modelVersion": model_version, "inputArtifactIds":inputs, "triggerAttemptId":trigger, "decision": decision}),
        )?;
        match decision {
            RoutingDecision::AnswerFromRuntime { .. } => return Err(Error::Conflict),
            RoutingDecision::Dispatch { capability_id, .. } => {
                let member: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM node_runs WHERE run_id=?1 AND node_key=?2)",
                    params![run, capability_id],
                    |row| row.get(0),
                )?;
                if !member {
                    return Err(Error::Conflict);
                }
                let id = uuid::Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO flow_deliveries(id,run_id,sequence,source_attempt_id,target_key,payload_artifact_id,state,routing_json)
                     VALUES(?1,?2,?3,?4,?5,?6,'queued',?7)",
                    params![id, run, sequence, source, capability_id,
                        evidence.first().map(|item| &item.id), json!(decision).to_string()],
                )?;
                event(
                    &tx,
                    run,
                    "flow.delivery_queued",
                    None,
                    source,
                    json!({"delivery_id":id,"target":capability_id,"sequence":sequence}),
                )?;
            }
            RoutingDecision::Complete { .. } | RoutingDecision::Answer { .. } => {
                let outcome = if evidence.iter().any(|item| {
                    matches!(
                        item.output["status"].as_str(),
                        Some("failed" | "changes_requested")
                    )
                }) {
                    "changes_requested"
                } else {
                    "approved"
                };
                tx.execute(
                    "UPDATE runs SET state='completed',outcome=?2,revision=revision+1 WHERE id=?1",
                    params![run, outcome],
                )?;
                event(
                    &tx,
                    run,
                    "workflow.completed",
                    None,
                    source,
                    json!({"outcome":outcome}),
                )?;
            }
            RoutingDecision::Blocked { reason } | RoutingDecision::Clarify { reason, .. } => {
                let outcome = if matches!(decision, RoutingDecision::Clarify { .. }) {
                    "clarification_blocked"
                } else {
                    "routing_blocked"
                };
                tx.execute(
                    "UPDATE runs SET state='blocked',outcome=?2,revision=revision+1 WHERE id=?1",
                    params![run, outcome],
                )?;
                event(
                    &tx,
                    run,
                    "workflow.blocked",
                    None,
                    None,
                    json!({"outcome":outcome,"reason":reason}),
                )?;
            }
        }
        let closing = match decision {
            RoutingDecision::Answer { message, .. } => Some(("answer", message.as_str())),
            RoutingDecision::Clarify { question, .. } => Some(("clarification", question.as_str())),
            RoutingDecision::Blocked { reason } if chat => Some(("blocked", reason.as_str())),
            _ => None,
        };
        if let Some((kind, message)) = closing {
            event(
                &tx,
                run,
                "archmage.final",
                None,
                None,
                json!({"kind":kind,"message":message.trim()}),
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn check_routing_point(
    tx: &Transaction<'_>,
    run: &str,
    generation: i64,
    sequence: i64,
) -> Result<()> {
    let valid: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM runs WHERE id=?1 AND state='running' AND owner_generation=?2)
             AND NOT EXISTS(SELECT 1 FROM control_requests WHERE run_id=?1 AND kind='cancel' AND state='requested')
             AND NOT EXISTS(SELECT 1 FROM flow_deliveries WHERE run_id=?1 AND state<>'completed')
             AND (SELECT COUNT(*) FROM flow_deliveries WHERE run_id=?1)=?3-1",
        params![run, generation, sequence],
        |row| row.get(0),
    )?;
    if !valid {
        return Err(Error::Conflict);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{artifact::ArtifactStore, process::ProcessIdentity};

    #[test]
    fn routing_dispatch_and_completion_are_durable_and_cannot_repeat() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("archmage.db");
        let mut store = Store::open(&path).unwrap();
        let run = store
            .create_run("Review the current changes", &["reviewer"])
            .unwrap();
        store.start_run(&run, 0).unwrap();
        let generation = store.claim_run_owner(&run).unwrap();
        let decision = RoutingDecision::Dispatch {
            capability_id: "reviewer".into(),
            artifact_ids: vec![],
            reason: "The task asks for review".into(),
        };
        store.begin_routing(&run, generation, 1).unwrap();
        store
            .apply_routing_decision(&run, generation, 1, "version", &[], &[], &decision)
            .unwrap();
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let newer = store.claim_run_owner(&run).unwrap();
        assert!(
            store
                .apply_routing_decision(&run, newer, 1, "version", &[], &[], &decision)
                .is_err()
        );
        let delivery = store.claim_flow_delivery(&run, newer).unwrap().unwrap();
        let node = store.nodes(&run).unwrap().remove(0);
        store.ready_node(&node.id, node.revision).unwrap();
        store.requeue_unstarted_routing_delivery(&run).unwrap();
        assert!(store.routing_can_resume(&run).unwrap());
        let claimed_again = store.claim_flow_delivery(&run, newer).unwrap().unwrap();
        assert_eq!(claimed_again.id, delivery.id);
        let node = store.nodes(&run).unwrap().remove(0);
        store.ready_node(&node.id, node.revision).unwrap();
        let attempt = store.begin_attempt(&node.id, node.revision + 1).unwrap();
        store
            .bind_flow_attempt(&delivery.id, newer, &attempt.id)
            .unwrap();
        store
            .attach_attempt_process(
                &attempt.id,
                attempt.revision,
                newer,
                &ProcessIdentity {
                    pid: 42,
                    pgid: 42,
                    started: "test".into(),
                },
            )
            .unwrap();
        let result =
            json!({"status":"changes_requested","summary_markdown":"Fix the reported issue"});
        let artifact = ArtifactStore::open(&temp.path().join("artifacts"))
            .unwrap()
            .publish(
                &mut store,
                &attempt.id,
                &serde_json::to_vec(&result).unwrap(),
                "application/json",
            )
            .unwrap();
        store
            .persist_flow_delivery(
                &delivery.id,
                newer,
                &attempt.id,
                &artifact,
                None,
                &result,
                "thread",
                None,
            )
            .unwrap();
        assert!(store.routing_can_resume(&run).unwrap());
        assert!(store.claim_flow_delivery(&run, newer).unwrap().is_none());
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let active = store.claim_run_owner(&run).unwrap();
        let evidence = store.routing_artifacts(&run).unwrap();
        let finish = RoutingDecision::Complete {
            artifact_ids: vec![artifact.clone()],
            reason: "The requested review is complete".into(),
        };
        assert!(
            store
                .apply_routing_decision(
                    &run,
                    newer,
                    2,
                    "version",
                    &[&artifact],
                    &[&evidence[0]],
                    &finish
                )
                .is_err()
        );
        store.begin_routing(&run, active, 2).unwrap();
        store
            .apply_routing_decision(
                &run,
                active,
                2,
                "version",
                &[&artifact],
                &[&evidence[0]],
                &finish,
            )
            .unwrap();
        let run_record = store.run_definition(&run).unwrap();
        assert_eq!(run_record.state, "completed");
        assert_eq!(run_record.outcome.as_deref(), Some("changes_requested"));
        assert_eq!(
            store
                .events(&run, 0)
                .unwrap()
                .iter()
                .filter(|event| event.event_type == "routing.decided")
                .count(),
            2
        );
    }

    #[test]
    fn cancellation_invalidates_pending_routing() {
        let temp = tempfile::tempdir().unwrap();
        let mut store = Store::open(&temp.path().join("archmage.db")).unwrap();
        let run = store.create_run("Test", &["tester"]).unwrap();
        store.start_run(&run, 0).unwrap();
        let generation = store.claim_run_owner(&run).unwrap();
        store.begin_routing(&run, generation, 1).unwrap();
        store.request_cancel(&run).unwrap();
        let decision = RoutingDecision::Blocked {
            reason: "missing task information".into(),
        };
        assert!(
            store
                .apply_routing_decision(&run, generation, 1, "version", &[], &[], &decision)
                .is_err()
        );
        assert!(store.flow_deliveries(&run).unwrap().is_empty());
        assert!(
            store
                .events(&run, 0)
                .unwrap()
                .iter()
                .all(|event| event.event_type != "routing.decided")
        );
    }
}
