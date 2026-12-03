//! 所选账号快速模式进入真实 HTTP/WS 正文，以及同请求重试冻结的执行合同

use super::*;
use async_trait::async_trait;
use gateway_core::provider_ports::priority_policy::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct AccountPolicy {
    mode: Mutex<AccountPriorityMode>,
    calls: AtomicUsize,
    observations: Mutex<Vec<PriorityQuotaObservation>>,
    observed_notify: tokio::sync::Notify,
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
        _: PriorityAutoRule,
        _: &str,
    ) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn clear_auto_holds(&self, _: &str) -> Result<ClearAutoHoldsResult, PriorityPolicyError> {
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
        _: Option<PriorityAutoRule>,
        _: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn clear_account_auto_hold(
        &self,
        _: &str,
        _: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
    async fn resolve(&self, id: &str, group: FastMode) -> Result<FastMode, PriorityPolicyError> {
        assert_eq!(id, "acct_provider_contract");
        self.calls.fetch_add(1, Ordering::SeqCst);
        let global = GlobalPriorityPolicy {
            revision: 1,
            mode: FastMode::Enabled,
            auto_rule: PriorityAutoRule::default(),
            active_auto_hold_count: 0,
        };
        Ok(resolve_effective_mode(
            chrono::Utc::now(),
            group,
            &global,
            *self.mode.lock().unwrap(),
            &global.auto_rule,
            &PriorityRuntimeState::default(),
        ))
    }
    async fn observe(
        &self,
        _: &str,
        observation: PriorityQuotaObservation,
    ) -> Result<(), PriorityPolicyError> {
        self.observations.lock().unwrap().push(observation);
        self.observed_notify.notify_waiters();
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
                observations: Mutex::new(Vec::new()),
                observed_notify: tokio::sync::Notify::new(),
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
        observations: Mutex::new(Vec::new()),
        observed_notify: tokio::sync::Notify::new(),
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
        observations: Mutex::new(Vec::new()),
        observed_notify: tokio::sync::Notify::new(),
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

#[tokio::test]
async fn passive_headers_only_emit_genuinely_observed_windows_with_owner_key() {
    let store = Arc::new(MemoryAccountStore::default());
    create_account(&store, "acct_provider_contract").await;
    let policy = Arc::new(AccountPolicy {
        mode: Mutex::new(AccountPriorityMode::Inherit),
        calls: AtomicUsize::new(0),
        observations: Mutex::new(Vec::new()),
        observed_notify: tokio::sync::Notify::new(),
    });
    let server = MockServer::start().await;
    let future_5h = (chrono::Utc::now() + chrono::Duration::hours(4)).timestamp();
    let future_7d = (chrono::Utc::now() + chrono::Duration::days(6)).timestamp();

    // 第一次响应同时返回 5h 与 weekly 窗口
    Mock::given(method("POST"))
        .and(path("/codex/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-codex-primary-used-percent", "12")
                .insert_header("x-codex-primary-window-minutes", "300")
                .insert_header("x-codex-primary-reset-at", future_5h.to_string())
                .insert_header("x-codex-secondary-used-percent", "35")
                .insert_header("x-codex-secondary-window-minutes", "10080")
                .insert_header("x-codex-secondary-reset-at", future_7d.to_string())
                .set_body_raw(format!("data: {}\n\n", completed()), "text/event-stream"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    // 第二次响应仅返回 5h 窗口（缺失周窗口）：绝不能把旧周窗口或 5h 当成新周窗口上报
    Mock::given(method("POST"))
        .and(path("/codex/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-codex-primary-used-percent", "18")
                .insert_header("x-codex-primary-window-minutes", "300")
                .insert_header("x-codex-primary-reset-at", future_5h.to_string())
                .set_body_raw(format!("data: {}\n\n", completed()), "text/event-stream"),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let (provider, _catalog_server) = priority_provider(&store, server.uri(), &policy).await;
    for (index, req_id) in ["req_passive_1", "req_passive_2"].into_iter().enumerate() {
        let notified = policy.observed_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let mut stream = provider
            .clone()
            .execute(
                request(false, None),
                context_with_fast_policy(req_id, CancellationToken::new(), FastMode::Default),
            )
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            event.unwrap();
        }
        // 被动快速模式观测在有界后台任务落库，用确定性 Notify 等待本条完成
        if policy.observations.lock().unwrap().len() <= index {
            tokio::time::timeout(std::time::Duration::from_secs(2), notified)
                .await
                .expect("background passive priority observation");
        }
    }

    let observations = policy.observations.lock().unwrap().clone();
    assert_eq!(observations.len(), 2);
    assert!(
        observations[0]
            .owner_key
            .as_deref()
            .is_some_and(|key| key.starts_with("acct_provider_contract:") && !key.ends_with(":-"))
    );
    assert_eq!(observations[0].windows.len(), 2);
    assert!(
        observations[0]
            .windows
            .iter()
            .any(|window| window.window == PriorityAutoWindow::Weekly)
    );
    assert!(
        observations[0]
            .windows
            .iter()
            .any(|window| window.window == PriorityAutoWindow::Primary5h)
    );

    // 第二次观测仅包含 5h，不含 weekly
    assert_eq!(observations[1].windows.len(), 1);
    assert_eq!(
        observations[1].windows[0].window,
        PriorityAutoWindow::Primary5h
    );
    assert!((observations[1].windows[0].used_percent - 18.0).abs() < f64::EPSILON);
}

#[tokio::test]
async fn named_bucket_update_does_not_advance_earlier_core_weekly_timestamp() {
    use gateway_protocol::openai::events::{parse_rate_limit_headers, parse_rate_limits_event};

    let store = Arc::new(MemoryAccountStore::default());
    create_account(&store, "acct_provider_contract").await;
    let account = store.account("acct_provider_contract").unwrap();
    let policy = Arc::new(AccountPolicy {
        mode: Mutex::new(AccountPriorityMode::Inherit),
        calls: AtomicUsize::new(0),
        observations: Mutex::new(Vec::new()),
        observed_notify: tokio::sync::Notify::new(),
    });
    let quota = CodexCredentialQuotaService::new(
        store.repository(),
        CodexWireProfileState::new(CodexWireProfile::default()),
        reqwest::Client::builder().no_proxy().build().unwrap(),
        OFFICIAL_CODEX_BASE_URL.to_owned(),
        Arc::new(crate::support::MemoryCooldownPort::new()),
        Arc::new(crate::support::TestLeaseCoordinator::default()),
        crate::support::runtime_policy(),
    )
    .with_priority_policy(Some(policy.clone()));

    let future_7d = (chrono::Utc::now() + chrono::Duration::days(6)).timestamp();
    let t1 = SystemTime::now() - std::time::Duration::from_secs(60);
    let t2 = SystemTime::now();

    // 较早时刻 t1 收到全账号核心周窗口（30%），较晚时刻 t2 收到独立具名桶更新
    let core_headers = parse_rate_limit_headers(&[
        ("x-codex-secondary-used-percent".to_owned(), "30".to_owned()),
        (
            "x-codex-secondary-window-minutes".to_owned(),
            "10080".to_owned(),
        ),
        (
            "x-codex-secondary-reset-at".to_owned(),
            future_7d.to_string(),
        ),
    ])
    .expect("core rate limit headers");
    let named_event = parse_rate_limits_event(&json!({
        "type": "codex.rate_limits",
        "limit_id": "codex_bengalfox",
        "limit_name": "GPT-5.3-Codex-Spark",
        "rate_limits": {
            "primary": {
                "used_percent": 15,
                "window_minutes": 300,
                "reset_at": future_7d
            }
        }
    }))
    .expect("named bucket rate limit event");

    let notified = policy.observed_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    quota
        .synchronize_passive_rate_limits_with_timestamps(
            &account,
            &[(t1, core_headers), (t2, named_event)],
        )
        .await
        .unwrap();
    if policy.observations.lock().unwrap().is_empty() {
        tokio::time::timeout(std::time::Duration::from_secs(2), notified)
            .await
            .expect("background passive priority observation");
    }

    let observations = policy.observations.lock().unwrap().clone();
    assert_eq!(observations.len(), 1);
    assert_eq!(
        observations[0].observed_at,
        chrono::DateTime::<chrono::Utc>::from(t1),
        "later named-bucket event must not advance earlier core weekly timestamp"
    );
    assert_eq!(observations[0].windows.len(), 1);
    assert_eq!(
        observations[0].windows[0].window,
        PriorityAutoWindow::Weekly
    );
    assert!((observations[0].windows[0].used_percent - 30.0).abs() < f64::EPSILON);
}
