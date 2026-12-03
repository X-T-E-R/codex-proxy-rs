//! 所选账号快速模式进入真实 HTTP/WS 正文，以及同请求重试冻结的执行合同

use super::*;
use async_trait::async_trait;
use gateway_core::provider_ports::priority_policy::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct AccountPolicy {
    mode: Mutex<AccountPriorityMode>,
    calls: AtomicUsize,
}

#[async_trait]
impl PriorityPolicyStore for AccountPolicy {
    async fn global(&self) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn update_global(
        &self,
        _: u64,
        _: FastMode,
        _: bool,
        _: &str,
    ) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn account(&self, _: &str) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn update_account(
        &self,
        _: &str,
        _: u64,
        _: AccountPriorityMode,
        _: Option<bool>,
        _: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn resolve(&self, id: &str, group: FastMode) -> Result<FastMode, PriorityPolicyError> {
        assert_eq!(id, "acct_provider_contract");
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.mode.lock().unwrap().resolve(FastMode::Enabled, group))
    }
    async fn observe(
        &self,
        _: &str,
        _: PriorityQuotaObservation,
    ) -> Result<(), PriorityPolicyError> {
        Ok(())
    }
}

async fn priority_provider(
    store: &Arc<MemoryAccountStore>,
    base_url: String,
    policy: &Arc<AccountPolicy>,
) -> (Arc<CodexProvider>, MockServer) {
    provider_with_catalog_tiers_and_policy(
        store,
        base_url,
        Some(policy.clone()),
        &[("acct_provider_contract", "gpt-5.4", &["priority"])],
    )
    .await
}

fn request(use_websocket: bool, tier: Option<&str>) -> ProviderRequest {
    let mut body = Map::from_iter([
        ("model".into(), json!("gpt-5.4")),
        ("input".into(), json!("hello")),
    ]);
    if let Some(tier) = tier {
        body.insert("service_tier".into(), json!(tier));
    }
    let payload = ProtocolPayload::json_object("openai", body)
        .unwrap()
        .with_context(Map::from_iter([(
            "use_websocket".into(),
            json!(use_websocket),
        )]));
    planned_request_with_presentation(
        "openai",
        Operation::Generate(GenerateRequest::from_protocol_payload(payload)),
        "gpt-5.4",
        Some(
            gateway_core::routing::ModelPresentation::new(None, None).with_service_tiers(vec![
                gateway_core::routing::ModelServiceTier::new("priority", "fast", "Fast"),
            ]),
        ),
    )
}

fn completed() -> Value {
    json!({"type":"response.completed","response":{"id":"resp_priority","model":"gpt-5.4","status":"completed","output":[]}})
}

#[tokio::test]
async fn account_override_reaches_http_and_websocket_with_group_cap_and_explicit_flex() {
    for websocket in [false, true] {
        for (account, group, requested, expected) in [
            (
                AccountPriorityMode::Inherit,
                FastMode::Default,
                None,
                Some("priority"),
            ),
            (
                AccountPriorityMode::Disabled,
                FastMode::Default,
                Some("priority"),
                Some("default"),
            ),
            (
                AccountPriorityMode::Enabled,
                FastMode::Disabled,
                Some("priority"),
                Some("default"),
            ),
            (
                AccountPriorityMode::Disabled,
                FastMode::Default,
                Some("flex"),
                Some("flex"),
            ),
            (
                AccountPriorityMode::Enabled,
                FastMode::Default,
                Some("flex"),
                Some("priority"),
            ),
        ] {
            let store = Arc::new(MemoryAccountStore::default());
            create_account(&store, "acct_provider_contract").await;
            let policy = Arc::new(AccountPolicy {
                mode: Mutex::new(account),
                calls: AtomicUsize::new(0),
            });
            let (base_url, http_server, ws_server) = if websocket {
                let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("http://{}", listener.local_addr().unwrap());
                let task = tokio::spawn(async move {
                    let (socket, _) = listener.accept().await.unwrap();
                    let mut socket = crate::transport::accept_codex_test_websocket(socket).await;
                    let sent = socket.next().await.unwrap().unwrap();
                    let body: Value = serde_json::from_str(sent.to_text().unwrap()).unwrap();
                    socket
                        .send(Message::Text(completed().to_string().into()))
                        .await
                        .unwrap();
                    body
                });
                (url, None, Some(task))
            } else {
                let server = MockServer::start().await;
                Mock::given(method("POST"))
                    .and(path("/codex/responses"))
                    .respond_with(
                        ResponseTemplate::new(200).set_body_raw(
                            format!("data: {}\n\n", completed()),
                            "text/event-stream",
                        ),
                    )
                    .expect(1)
                    .mount(&server)
                    .await;
                (server.uri(), Some(server), None)
            };
            let (provider, _catalog_server) = priority_provider(&store, base_url, &policy).await;
            let mut stream = provider
                .execute(
                    request(websocket, requested),
                    context_with_fast_policy("req_priority_wire", CancellationToken::new(), group),
                )
                .await
                .unwrap();
            while let Some(event) = stream.next().await {
                event.unwrap();
            }
            let body = if let Some(server) = http_server {
                let requests = server.received_requests().await.unwrap();
                captured_request_body(&requests[0])
            } else {
                ws_server.unwrap().await.unwrap()
            };
            assert_eq!(body.get("service_tier").and_then(Value::as_str), expected);
            assert_eq!(policy.calls.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn same_request_reuses_account_tier_after_auto_off_but_next_request_observes_disable() {
    let store = Arc::new(MemoryAccountStore::default());
    create_account(&store, "acct_provider_contract").await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/codex/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(format!("data: {}\n\n", completed()), "text/event-stream"),
        )
        .expect(3)
        .mount(&server)
        .await;
    let policy = Arc::new(AccountPolicy {
        mode: Mutex::new(AccountPriorityMode::Enabled),
        calls: AtomicUsize::new(0),
    });
    let (provider, _catalog_server) = priority_provider(&store, server.uri(), &policy).await;
    let frozen = context_with_fast_policy(
        "req_before_auto_off",
        CancellationToken::new(),
        FastMode::Default,
    );
    for (index, context) in [
        frozen.clone(),
        frozen,
        context_with_fast_policy(
            "req_after_auto_off",
            CancellationToken::new(),
            FastMode::Default,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            *policy.mode.lock().unwrap() = AccountPriorityMode::Disabled;
        }
        let mut stream = provider
            .clone()
            .execute(request(false, None), context)
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
    }
    let requests = server.received_requests().await.unwrap();
    let tiers: Vec<_> = requests
        .iter()
        .map(captured_request_body)
        .map(|body| body.get("service_tier").cloned())
        .collect();
    assert_eq!(
        tiers,
        vec![Some(json!("priority")), Some(json!("priority")), None]
    );
    assert_eq!(policy.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn api_key_account_keeps_native_group_tier_without_querying_oauth_priority_policy() {
    let store = Arc::new(MemoryAccountStore::default());
    let server = MockServer::start().await;
    store
        .seed_api_key(
            "acct_provider_contract",
            server.uri(),
            provider_openai::credential::ResponsesTransport::Http,
        )
        .await;
    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": [{"id": "gpt-5.4"}]})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(format!("data: {}\n\n", completed()), "text/event-stream"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let policy = Arc::new(AccountPolicy {
        mode: Mutex::new(AccountPriorityMode::Enabled),
        calls: AtomicUsize::new(0),
    });
    let (provider, _catalog_server) = priority_provider(&store, server.uri(), &policy).await;
    let mut stream = provider
        .execute(
            request(false, Some("priority")),
            context_with_fast_policy(
                "req_api_key_priority",
                CancellationToken::new(),
                FastMode::Disabled,
            ),
        )
        .await
        .unwrap();
    while let Some(event) = stream.next().await {
        event.unwrap();
    }
    let requests = server.received_requests().await.unwrap();
    let post = requests
        .iter()
        .find(|req| req.method == wiremock::http::Method::POST)
        .expect("POST /responses");
    assert_eq!(captured_request_body(post)["service_tier"], "default");
    assert_eq!(policy.calls.load(Ordering::SeqCst), 0);
}
