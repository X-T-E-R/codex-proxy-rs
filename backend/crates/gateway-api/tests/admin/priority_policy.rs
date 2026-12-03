//! 快速模式真实路由的 Ultrafast、双向自动规则校验、解除自动暂停与 CAS wire 合同

use std::collections::BTreeMap;

use super::*;
use axum::http::StatusCode;
use chrono::Utc;
use gateway_core::{account::FastMode, provider_ports::priority_policy::*};

#[derive(Default)]
struct MemoryPriorityState {
    global: Option<GlobalPriorityPolicy>,
    accounts: BTreeMap<
        String,
        (
            u64,
            AccountPriorityMode,
            Option<PriorityAutoRule>,
            PriorityRuntimeState,
        ),
    >,
}

#[derive(Default)]
pub(super) struct MemoryPriority(Mutex<MemoryPriorityState>);

impl MemoryPriority {
    fn global_unlocked(state: &MemoryPriorityState) -> GlobalPriorityPolicy {
        let mut policy = state.global.clone().unwrap_or(GlobalPriorityPolicy {
            revision: 0,
            mode: FastMode::Default,
            auto_rule: PriorityAutoRule::default(),
            active_auto_hold_count: 0,
        });
        policy.active_auto_hold_count = state
            .accounts
            .values()
            .filter(|(_, _, _, runtime)| runtime.auto_hold.is_some())
            .count() as u64;
        policy
    }

    pub(super) fn seed_account(
        &self,
        id: &str,
        mode: AccountPriorityMode,
        auto_rule: Option<PriorityAutoRule>,
        runtime: PriorityRuntimeState,
    ) {
        self.0
            .lock()
            .unwrap()
            .accounts
            .insert(id.to_owned(), (0, mode, auto_rule, runtime));
    }
}

#[async_trait]
impl PriorityPolicyStore for MemoryPriority {
    async fn global(&self) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        let state = self.0.lock().unwrap();
        Ok(Self::global_unlocked(&state))
    }

    async fn update_global(
        &self,
        expected: u64,
        mode: FastMode,
        auto_rule: PriorityAutoRule,
        _: &str,
    ) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        auto_rule.validate()?;
        let mut state = self.0.lock().unwrap();
        let current = Self::global_unlocked(&state);
        if current.revision != expected {
            return Err(PriorityPolicyError::Conflict);
        }
        let rule_changed = current.auto_rule != auto_rule;
        if rule_changed {
            for (_, _, account_rule, runtime) in state.accounts.values_mut() {
                if account_rule.is_none() {
                    runtime.auto_hold = None;
                    runtime.auto_hold_reset_at = None;
                    runtime.auto_hold_at = None;
                }
            }
        }
        state.global = Some(GlobalPriorityPolicy {
            revision: expected + 1,
            mode,
            auto_rule,
            active_auto_hold_count: 0,
        });
        Ok(Self::global_unlocked(&state))
    }

    async fn clear_auto_holds(&self, _: &str) -> Result<ClearAutoHoldsResult, PriorityPolicyError> {
        let mut state = self.0.lock().unwrap();
        let mut cleared = 0_u64;
        for (_, _, _, runtime) in state.accounts.values_mut() {
            if runtime.auto_hold.is_some() {
                runtime.auto_hold = None;
                runtime.auto_hold_reset_at = None;
                runtime.auto_hold_at = None;
                cleared += 1;
            }
        }
        Ok(ClearAutoHoldsResult {
            cleared_count: cleared,
        })
    }

    async fn account(&self, id: &str) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        let state = self.0.lock().unwrap();
        let global = Self::global_unlocked(&state);
        let (revision, mode, auto_rule, runtime) = state.accounts.get(id).cloned().unwrap_or((
            0,
            AccountPriorityMode::Inherit,
            None,
            PriorityRuntimeState::default(),
        ));
        Ok(build_account_priority_policy(
            Utc::now(),
            id,
            revision,
            global,
            mode,
            auto_rule,
            &runtime,
        ))
    }

    async fn update_account(
        &self,
        id: &str,
        expected: u64,
        mode: AccountPriorityMode,
        auto_rule: Option<PriorityAutoRule>,
        _: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        if let Some(rule) = &auto_rule {
            rule.validate()?;
        }
        let mut state = self.0.lock().unwrap();
        let entry = state.accounts.entry(id.to_owned()).or_insert((
            0,
            AccountPriorityMode::Inherit,
            None,
            PriorityRuntimeState::default(),
        ));
        if entry.0 != expected {
            return Err(PriorityPolicyError::Conflict);
        }
        entry.0 += 1;
        entry.1 = mode;
        entry.2 = auto_rule;
        entry.3.auto_hold = None;
        entry.3.auto_hold_reset_at = None;
        entry.3.auto_hold_at = None;
        let (revision, mode, auto_rule, runtime) = entry.clone();
        let global = Self::global_unlocked(&state);
        Ok(build_account_priority_policy(
            Utc::now(),
            id,
            revision,
            global,
            mode,
            auto_rule,
            &runtime,
        ))
    }

    async fn clear_account_auto_hold(
        &self,
        id: &str,
        _: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        let mut state = self.0.lock().unwrap();
        if let Some((_, _, _, runtime)) = state.accounts.get_mut(id) {
            runtime.auto_hold = None;
            runtime.auto_hold_reset_at = None;
            runtime.auto_hold_at = None;
        }
        let (revision, mode, auto_rule, runtime) = state.accounts.get(id).cloned().unwrap_or((
            0,
            AccountPriorityMode::Inherit,
            None,
            PriorityRuntimeState::default(),
        ));
        let global = Self::global_unlocked(&state);
        Ok(build_account_priority_policy(
            Utc::now(),
            id,
            revision,
            global,
            mode,
            auto_rule,
            &runtime,
        ))
    }

    async fn resolve(&self, _: &str, _: FastMode) -> Result<FastMode, PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }

    async fn observe(
        &self,
        _: &str,
        _: PriorityQuotaObservation,
    ) -> Result<(), PriorityPolicyError> {
        Err(PriorityPolicyError::Unavailable)
    }
}

#[tokio::test]
async fn priority_http_ultrafast_auto_rules_validation_and_clear_auto_holds() {
    let fixture = AdminTestFixture::new().await;
    fixture.auth.insert_session("valid-session");

    // 预置两个自动暂停账号和一个手工禁用账号
    fixture.priority_policy.seed_account(
        "acct_held_reset",
        AccountPriorityMode::Inherit,
        None,
        PriorityRuntimeState {
            auto_hold: Some(PriorityAutoHold::QuotaReset),
            auto_hold_at: Some(Utc::now()),
            ..Default::default()
        },
    );
    fixture.priority_policy.seed_account(
        "acct_held_ceiling",
        AccountPriorityMode::Inherit,
        Some(PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            stop_on_reset: false,
            stop_at_used_percent: Some(85),
            auto_enable: None,
        }),
        PriorityRuntimeState {
            auto_hold: Some(PriorityAutoHold::QuotaCeiling),
            auto_hold_at: Some(Utc::now()),
            ..Default::default()
        },
    );
    fixture.priority_policy.seed_account(
        "acct_manual_disabled",
        AccountPriorityMode::Disabled,
        None,
        PriorityRuntimeState::default(),
    );

    let initial = quota_policy::request(&fixture, "/api/admin/priority-policy", None, true).await;
    assert_eq!(initial.0, StatusCode::OK);
    assert_eq!(initial.1["data"]["autoRule"]["window"], "weekly");
    assert_eq!(initial.1["data"]["autoRule"]["stopOnReset"], false);
    assert_eq!(initial.1["data"]["activeAutoHoldCount"], 2);

    // 全局支持 ultrafast 与双向自动规则
    let command = serde_json::json!({
        "expectedRevision": 0,
        "mode": "ultrafast",
        "autoRule": {
            "window": "weekly",
            "stopOnReset": true,
            "stopAtUsedPercent": 85,
            "autoEnable": {
                "targetMode": "ultrafast",
                "leadHours": 24,
                "maxUsedPercent": 60
            }
        }
    });
    let saved = quota_policy::request(
        &fixture,
        "/api/admin/priority-policy/update",
        Some(command.clone()),
        true,
    )
    .await;
    assert_eq!(saved.0, StatusCode::OK);
    assert_eq!(saved.1["data"]["mode"], "ultrafast");
    assert_eq!(saved.1["data"]["autoRule"]["stopOnReset"], true);
    assert_eq!(saved.1["data"]["autoRule"]["stopAtUsedPercent"], 85);
    assert_eq!(
        saved.1["data"]["autoRule"]["autoEnable"]["targetMode"],
        "ultrafast"
    );
    // 变更全局自动规则清理继承账号的旧 hold，自定义规则账号的 hold 仍保留
    assert_eq!(saved.1["data"]["activeAutoHoldCount"], 1);

    // 旧 revision 返回 409
    assert_eq!(
        quota_policy::request(
            &fixture,
            "/api/admin/priority-policy/update",
            Some(command),
            true,
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    // 非法规则参数返回 400（5h 窗口 leadHours=5 越界；autoEnable.maxUsedPercent > stopAtUsedPercent）
    for invalid_rule in [
        serde_json::json!({
            "window": "5h",
            "stopOnReset": false,
            "stopAtUsedPercent": null,
            "autoEnable": { "targetMode": "enabled", "leadHours": 5, "maxUsedPercent": 50 }
        }),
        serde_json::json!({
            "window": "weekly",
            "stopOnReset": false,
            "stopAtUsedPercent": 70,
            "autoEnable": { "targetMode": "ultrafast", "leadHours": 24, "maxUsedPercent": 75 }
        }),
        serde_json::json!({
            "window": "weekly",
            "stopOnReset": false,
            "stopAtUsedPercent": null,
            "autoEnable": { "targetMode": "disabled", "leadHours": 24, "maxUsedPercent": 50 }
        }),
    ] {
        let rejected = quota_policy::request(
            &fixture,
            "/api/admin/priority-policy/update",
            Some(serde_json::json!({
                "expectedRevision": 1,
                "mode": "default",
                "autoRule": invalid_rule
            })),
            true,
        )
        .await;
        assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    }

    // 单账号解除自动暂停
    let cleared_one = quota_policy::request(
        &fixture,
        "/api/admin/accounts/priority-policy/clear-auto-hold",
        Some(serde_json::json!({"accountId": "acct_held_ceiling"})),
        true,
    )
    .await;
    assert_eq!(cleared_one.0, StatusCode::OK);
    assert_eq!(
        cleared_one.1["data"]["status"]["autoHold"],
        serde_json::Value::Null
    );

    // 重新注入一个自动暂停账号（同时带检查点，验证服务端格式化 resetAtDisplay 与详情页保留可清除锁）
    let now = Utc::now();
    fixture.priority_policy.seed_account(
        "acct_held_again",
        AccountPriorityMode::Inherit,
        None,
        PriorityRuntimeState {
            auto_hold: Some(PriorityAutoHold::QuotaReset),
            auto_hold_reset_at: Some(now + chrono::Duration::hours(12)),
            auto_hold_at: Some(now),
            checkpoint: Some(PriorityAccountCheckpoint {
                owner_key: "acct_held_again:u1:ws1".to_owned(),
                observed_at: now,
                windows: vec![PriorityWindowCheckpoint {
                    window: PriorityAutoWindow::Weekly,
                    key: "codex:604800".to_owned(),
                    observed_at: now,
                    reset_at: now + chrono::Duration::hours(12),
                    used_percent: 25.0,
                }],
            }),
        },
    );
    let held_detail = quota_policy::request(
        &fixture,
        "/api/admin/accounts/priority-policy?accountId=acct_held_again",
        None,
        true,
    )
    .await;
    assert_eq!(held_detail.0, StatusCode::OK);
    // 即使富余自动开启生效，详情页仍保留可清除的 autoHold，且 checkpoint 携带服务端格式化 resetAtDisplay
    assert_eq!(held_detail.1["data"]["status"]["autoActive"], true);
    assert_eq!(held_detail.1["data"]["status"]["autoHold"], "quota_reset");
    assert!(
        held_detail.1["data"]["status"]["checkpoint"]["resetAtDisplay"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
    );
    let cleared_all = quota_policy::request(
        &fixture,
        "/api/admin/priority-policy/clear-auto-holds",
        Some(serde_json::json!({})),
        true,
    )
    .await;
    assert_eq!(cleared_all.0, StatusCode::OK);
    assert_eq!(cleared_all.1["data"]["clearedCount"], 1);

    let manual = quota_policy::request(
        &fixture,
        "/api/admin/accounts/priority-policy?accountId=acct_manual_disabled",
        None,
        true,
    )
    .await;
    assert_eq!(manual.0, StatusCode::OK);
    assert_eq!(manual.1["data"]["mode"], "disabled");
    assert_eq!(manual.1["data"]["effectiveMode"], "disabled");

    // 账号 5 态 mode 与可空 autoRule 覆盖（null 继承 / 显式全关 / 自定义）
    let explicit_off = serde_json::json!({
        "window": "weekly",
        "stopOnReset": false,
        "stopAtUsedPercent": null,
        "autoEnable": null
    });
    let saved_off = quota_policy::request(
        &fixture,
        "/api/admin/accounts/priority-policy/update",
        Some(serde_json::json!({
            "accountId": "acct_test",
            "expectedRevision": 0,
            "mode": "default",
            "autoRule": explicit_off
        })),
        true,
    )
    .await;
    assert_eq!(saved_off.0, StatusCode::OK);
    assert_eq!(saved_off.1["data"]["mode"], "default");
    assert_eq!(saved_off.1["data"]["effectiveMode"], "default");
    assert_eq!(saved_off.1["data"]["autoRule"]["stopOnReset"], false);
    assert_eq!(
        saved_off.1["data"]["effectiveAutoRule"]["stopOnReset"],
        false
    );

    let saved_ultra = quota_policy::request(
        &fixture,
        "/api/admin/accounts/priority-policy/update",
        Some(serde_json::json!({
            "accountId": "acct_test",
            "expectedRevision": 1,
            "mode": "ultrafast",
            "autoRule": null
        })),
        true,
    )
    .await;
    assert_eq!(saved_ultra.0, StatusCode::OK);
    assert_eq!(saved_ultra.1["data"]["mode"], "ultrafast");
    assert_eq!(saved_ultra.1["data"]["effectiveMode"], "ultrafast");
    assert_eq!(saved_ultra.1["data"]["autoRule"], serde_json::Value::Null);
    assert_eq!(
        saved_ultra.1["data"]["effectiveAutoRule"]["stopOnReset"],
        true
    );
}

#[tokio::test]
async fn accounts_list_embeds_priority_summary_without_extra_requests() {
    use chrono::Utc;
    use gateway_admin::model::{
        Revision,
        accounts::{AccountCapacity, AccountPageItem, AccountRecord},
    };
    use gateway_core::account::{
        AccountStatusFacts, CredentialState, QuotaState, resolve_account_status,
    };

    let fixture = AdminTestFixture::new().await;
    fixture.auth.insert_session("valid-session");
    let now = Utc::now();
    let facts = AccountStatusFacts {
        enabled: true,
        credential_state: CredentialState::Ready,
        access_token_expires_at: None,
        quota: QuotaState::unknown(),
        cooldown: None,
        last_error_reason: None,
        last_error_message: None,
    };
    *fixture.account.lock().unwrap() = Some(AccountPageItem {
        account: AccountRecord {
            outbound_proxy_id: None,
            outbound_proxy_enabled: true,
            id: "acct_list_priority".to_owned(),
            provider_kind: gateway_core::routing::ProviderKind::new("openai").unwrap(),
            groups: Vec::new(),
            name: "listed oauth account".to_owned(),
            notes: None,
            email: Some("listed@example.com".to_owned()),
            upstream_user_id: Some("user_listed".to_owned()),
            upstream_account_id: Some("ws_listed".to_owned()),
            plan_type: Some("pro".to_owned()),
            authentication_kind: "oauth".to_owned(),
            credential_revision: Revision::new(1).unwrap(),
            has_refresh_token: true,
            access_token_expires_at: None,
            next_refresh_at: None,
            enabled: true,
            concurrency_limit: None,
            weight: Default::default(),
            model_access: Default::default(),
            outbound_proxy: None,
            credential_state: facts.credential_state,
            credential_observed_at: now,
            quota: facts.quota,
            last_error_reason: None,
            last_error_message: None,
            created_at: now,
            updated_at: now,
            feature_opt_outs: Default::default(),
        },
        capacity: AccountCapacity {
            used_slots: None,
            total_slots: None,
        },
        projection: resolve_account_status(&facts, now.into()),
        priority_summary: Some(AccountPrioritySummary {
            mode: AccountPriorityMode::Inherit,
            effective_mode: FastMode::Ultrafast,
            auto_hold: None,
            auto_active: true,
            reason: "auto_enabled".to_owned(),
        }),
    });

    let response = quota_policy::request(&fixture, "/api/admin/accounts", None, true).await;
    assert_eq!(response.0, StatusCode::OK);
    let summary = &response.1["data"]["items"][0]["prioritySummary"];
    assert_eq!(summary["mode"], "inherit");
    assert_eq!(summary["effectiveMode"], "ultrafast");
    assert_eq!(summary["autoHold"], serde_json::Value::Null);
    assert_eq!(summary["autoActive"], true);
    assert_eq!(summary["reason"], "auto_enabled");
}
