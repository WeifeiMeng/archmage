use super::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn configuration_version_preserves_earlier_credentials() {
    let temp = tempfile::tempdir().unwrap();
    let store = RoutingConfigStore::new_for_test(temp.path());
    assert!(store.current().unwrap().is_none());
    let first = store
        .save(DEEPSEEK_BASE_URL, DEFAULT_ROUTING_MODEL, Some("first-key"))
        .unwrap();
    let reused = store
        .save(DEEPSEEK_BASE_URL, "deepseek-v4-pro", None)
        .unwrap();
    let updated = store
        .save(DEEPSEEK_BASE_URL, "deepseek-v4-pro", Some("updated-key"))
        .unwrap();
    assert_ne!(first.version, reused.version);
    assert_eq!(first.credential_ref, reused.credential_ref);
    assert_ne!(first.credential_ref, updated.credential_ref);
    assert_eq!(store.current().unwrap(), Some(updated.clone()));
    let reopened = RoutingConfigStore::new_for_test(temp.path());
    assert_eq!(
        reopened.credential(&first.credential_ref).unwrap(),
        "first-key"
    );
    assert_eq!(
        reopened.credential(&updated.credential_ref).unwrap(),
        "updated-key"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = temp.path().join("routing-credentials");
        let credential = root.join(&updated.credential_ref);
        assert_eq!(
            fs::metadata(root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(credential).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let settings = std::fs::read_to_string(store.settings_path()).unwrap();
    assert!(!settings.contains("first-key"));
    assert!(!settings.contains("updated-key"));
    assert!(
        store
            .save("https://elsewhere.example", DEFAULT_ROUTING_MODEL, None)
            .is_err()
    );
    assert!(
        store
            .save(DEEPSEEK_BASE_URL, "invalid model id", None)
            .is_err()
    );
}

#[test]
fn legacy_settings_keep_the_endpoint_and_require_reentering_the_key() {
    let temp = tempfile::tempdir().unwrap();
    let store = RoutingConfigStore::new_for_test(temp.path());
    let legacy = RoutingConfigRef {
        version: Uuid::new_v4().to_string(),
        base_url: format!("{DEEPSEEK_BASE_URL}/"),
        model: DEFAULT_ROUTING_MODEL.to_owned(),
        credential_ref: Uuid::new_v4().to_string(),
        verified_at: Some(1),
    };
    fs::write(store.settings_path(), serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert_eq!(store.current().unwrap(), Some(legacy.clone()));
    assert!(
        store
            .validate(&legacy)
            .unwrap_err()
            .to_string()
            .contains("re-enter")
    );
    assert!(store.save(&legacy.base_url, &legacy.model, None).is_err());
    let replaced = store
        .save(&legacy.base_url, &legacy.model, Some("replacement"))
        .unwrap();
    assert_ne!(replaced.credential_ref, legacy.credential_ref);
    store.validate(&replaced).unwrap();
}

#[test]
fn bounded_response_strictly_rejects_extra_fields_and_incomplete_output() {
    let response = |content: serde_json::Value, finish_reason: &str| {
        serde_json::to_vec(&json!({"choices":[{"finish_reason": finish_reason, "message":{"content":content.to_string()}}]})).unwrap()
    };

    let allowed = response(
        json!({"action":"blocked", "reason":"Requires a reviewer"}),
        "stop",
    );
    assert_eq!(
        parse_response(&allowed).unwrap(),
        RoutingDecision::Blocked {
            reason: "Requires a reviewer".into()
        }
    );

    let unexpected = response(
        json!({"action":"dispatch", "capability_id":"reviewer", "artifact_ids":[], "reason":"Review", "workspace":"/tmp"}),
        "stop",
    );
    assert!(parse_response(&unexpected).unwrap_err().is_retryable());

    let incomplete = response(
        json!({"action":"complete", "artifact_ids":[], "reason":"Too soon"}),
        "length",
    );
    let incomplete = parse_response(&incomplete).unwrap_err();
    assert!(incomplete.is_retryable());
    assert!(incomplete.to_string().contains("did not finish"));

    let excessive = response(
        json!({"action":"blocked", "reason":"中".repeat(400)}),
        "stop",
    );
    assert!(parse_response(&excessive).unwrap_err().is_retryable());
}

#[test]
fn input_budget_keeps_task_and_newest_deliveries_for_validation() {
    let input = RoutingInput {
        runtime_facts: BTreeMap::new(),
        task: "a".repeat(MAX_INPUT_BYTES - 2200),
        members: vec![RoutingMember {
            capability_id: "reviewer".into(),
            description: "Review changes".into(),
        }],
        previous_result: Some("b".repeat(3072)),
        deliveries: ["latest", "older"]
            .into_iter()
            .map(|id| RoutingDelivery {
                artifact_id: id.into(),
                capability_id: "reviewer".into(),
                status: "passed".into(),
                summary: "验".repeat(600),
            })
            .collect(),
    };
    let bounded = input.bounded_for_request().unwrap();
    assert_eq!(bounded.task, input.task);
    assert_eq!(bounded.deliveries.len(), 1);
    assert_eq!(bounded.deliveries[0].artifact_id, "latest");
    assert!(bounded.previous_result.is_none());
    let encoded = encode_input(&bounded).unwrap();
    assert!(encoded.len() <= MAX_INPUT_BYTES);
    assert_eq!(
        encode_input(&bounded.bounded_for_request().unwrap()).unwrap(),
        encoded
    );
}

#[tokio::test]
async fn tests_connection_using_synthetic_json_without_tools() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let header_end = loop {
            request.push(stream.read_u8().await.unwrap());
            if request.ends_with(b"\r\n\r\n") {
                break request.len();
            }
        };
        let headers = std::str::from_utf8(&request).unwrap().to_lowercase();
        assert!(headers.starts_with("post /chat/completions http/1.1"));
        assert!(headers.contains("authorization: bearer synthetic-key"));
        let length: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        request.resize(header_end + length, 0);
        stream.read_exact(&mut request[header_end..]).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&request[header_end..]).unwrap();
        assert_eq!(body["model"], DEFAULT_ROUTING_MODEL);
        assert_eq!(body["response_format"]["type"], "json_object");
        assert_eq!(body["thinking"]["type"], "disabled");
        assert_eq!(body["stream"], false);
        assert!(body.get("tools").is_none());
        let input: serde_json::Value =
            serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
        assert_eq!(input["members"][0]["capability_id"], "routing-test");
        assert_eq!(input["deliveries"], json!([]));
        let response = json!({"choices":[{"finish_reason":"stop","message":{"content":r#"{"action":"dispatch","capability_id":"routing-test","artifact_ids":[],"reason":"Synthetic check"}"#}}]}).to_string();
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        );
        stream.write_all(wire.as_bytes()).await.unwrap();
    });
    let temp = tempfile::tempdir().unwrap();
    let store = RoutingConfigStore::new_for_test(temp.path());
    assert!(
        store
            .save_verified(&url, DEFAULT_ROUTING_MODEL, Some("synthetic-key"))
            .is_err()
    );
    store
        .test_connection(&url, DEFAULT_ROUTING_MODEL, Some("synthetic-key"))
        .await
        .unwrap();
    server.await.unwrap();
    assert!(store.current().unwrap().is_none());
    assert!(
        store
            .save_verified(&url, DEFAULT_ROUTING_MODEL, Some("different-key"))
            .is_err()
    );
    assert!(
        store
            .save_verified(&url, "different-model", Some("synthetic-key"))
            .is_err()
    );
    let saved = store
        .save_verified(&url, DEFAULT_ROUTING_MODEL, Some("synthetic-key"))
        .unwrap();
    assert!(saved.verified_at.is_some());
    let reopened = RoutingConfigStore::new_for_test(temp.path());
    assert_eq!(reopened.current().unwrap(), Some(saved));
    assert!(
        !fs::read_to_string(store.settings_path())
            .unwrap()
            .contains("synthetic-key")
    );
}
