//! 快速模式 Ultrafast、双向自动调度规则、身份隔离、免冲突观测与解除自动暂停的 PostgreSQL 合同

use super::TestDatabase;
use chrono::{Duration, Utc};
use gateway_core::{account::FastMode, provider_ports::priority_policy::*};
use gateway_store::postgres::PgPriorityPolicyStore;

fn weekly_obs(
    credential_revision: u64,
    owner_key: Option<&str>,
    observed_at: chrono::DateTime<Utc>,
    reset_at: chrono::DateTime<Utc>,
    used_percent: f64,
) -> PriorityQuotaObservation {
    PriorityQuotaObservation {
        credential_revision,
        owner_key: owner_key.map(str::to_owned),
        observed_at,
        windows: vec![PriorityWindowObservation {
            window: PriorityAutoWindow::Weekly,
            key: "codex:604800".to_owned(),
            reset_at,
            used_percent,
        }],
    }
}

#[tokio::test]
async fn global_account_cas_reset_ceiling_auto_enable_and_clear_holds_without_touching_manual() {
    let Some(db) = TestDatabase::create("priority_policy").await else {
        return;
    };
    for id in ["acct_auto", "acct_manual", "acct_other"] {
        sqlx::query(
            "insert into provider_accounts(id,provider_kind,name,authentication_kind,provider_credentials_json,credential_revision,has_refresh_token,enabled,credential_state,credential_observed_at,created_at,updated_at) \
             values($1,'openai',$1,'oauth','{}',1,false,true,'ready',now(),now(),now())",
        )
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();
    }
    let store = PgPriorityPolicyStore::new(db.pool.clone());
    let rule = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: true,
        stop_at_used_percent: Some(85),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Ultrafast,
            lead_hours: 24,
            max_used_percent: 60,
        }),
    };
    let global = store
        .update_global(0, FastMode::Ultrafast, rule, "test")
        .await
        .unwrap();
    assert_eq!(global.mode, FastMode::Ultrafast);
    assert_eq!(
        store.resolve("acct_auto", FastMode::Default).await.unwrap(),
        FastMode::Ultrafast
    );

    // 手工禁用账号不受自动化与一键解除影响
    store
        .update_account(
            "acct_manual",
            0,
            AccountPriorityMode::Disabled,
            None,
            "test",
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .update_account("acct_manual", 0, AccountPriorityMode::Enabled, None, "test")
            .await
            .unwrap_err(),
        PriorityPolicyError::Conflict
    );

    // 建基线：记录检查点但不递增管理员 revision
    let now = Utc::now();
    let reset_1 = now + Duration::hours(12);
    store
        .observe(
            "acct_auto",
            weekly_obs(
                1,
                Some("acct_auto:u1:ws1"),
                now - Duration::minutes(5),
                reset_1,
                30.0,
            ),
        )
        .await
        .unwrap();
    let after_baseline = store.account("acct_auto").await.unwrap();
    assert_eq!(after_baseline.revision, 0);
    assert!(after_baseline.status.armed);
    assert!(after_baseline.status.auto_active);
    assert_eq!(after_baseline.effective_mode, FastMode::Ultrafast);

    // credential_revision 递增（模拟 Set-Cookie / OAuth 刷新）后写时校验需匹配新 revision，且跨样本仍正常触发上限与重置
    sqlx::query("update provider_accounts set credential_revision = 2 where id = 'acct_auto'")
        .execute(&db.pool)
        .await
        .unwrap();
    // 旧 revision 写入被丢弃
    store
        .observe(
            "acct_auto",
            weekly_obs(1, Some("acct_auto:u1:ws1"), now, reset_1, 90.0),
        )
        .await
        .unwrap();
    assert_eq!(
        store.account("acct_auto").await.unwrap().status.auto_hold,
        None
    );

    // 新 revision 达到上限 85%：锁存 QuotaCeiling，不递增管理员 revision，手工 mode 仍保持 Inherit
    store
        .observe(
            "acct_auto",
            weekly_obs(2, Some("acct_auto:u1:ws1"), now, reset_1, 88.0),
        )
        .await
        .unwrap();
    let held_ceiling = store.account("acct_auto").await.unwrap();
    assert_eq!(held_ceiling.revision, 0);
    assert_eq!(held_ceiling.mode, AccountPriorityMode::Inherit);
    assert_eq!(
        held_ceiling.status.auto_hold,
        Some(PriorityAutoHold::QuotaCeiling)
    );
    assert_eq!(
        store.resolve("acct_auto", FastMode::Default).await.unwrap(),
        FastMode::Disabled
    );

    // 自然跨代重置：清理旧 QuotaCeiling 并锁存 QuotaReset
    let reset_2 = reset_1 + Duration::days(7);
    store
        .observe(
            "acct_auto",
            weekly_obs(
                2,
                Some("acct_auto:u1:ws1"),
                reset_1 + Duration::seconds(10),
                reset_2,
                2.0,
            ),
        )
        .await
        .unwrap();
    let held_reset = store.account("acct_auto").await.unwrap();
    assert_eq!(held_reset.revision, 0);
    assert_eq!(held_reset.mode, AccountPriorityMode::Inherit);
    assert_eq!(
        held_reset.status.auto_hold,
        Some(PriorityAutoHold::QuotaReset)
    );
    assert_eq!(
        store.resolve("acct_auto", FastMode::Default).await.unwrap(),
        FastMode::Disabled
    );
    assert_eq!(
        store
            .resolve("acct_other", FastMode::Default)
            .await
            .unwrap(),
        FastMode::Ultrafast
    );
    assert_eq!(store.global().await.unwrap().active_auto_hold_count, 1);

    // 全局一键解除仅清 auto_hold，手工 disabled 不受影响
    let cleared = store.clear_auto_holds("admin").await.unwrap();
    assert_eq!(cleared.cleared_count, 1);
    assert_eq!(store.global().await.unwrap().active_auto_hold_count, 0);
    assert_eq!(
        store.resolve("acct_auto", FastMode::Default).await.unwrap(),
        FastMode::Ultrafast
    );
    assert_eq!(
        store.account("acct_manual").await.unwrap().mode,
        AccountPriorityMode::Disabled
    );

    // 审计表记录了 system:quota_ceiling 与 system:quota_reset
    let reset_audits: i64 = sqlx::query_scalar(
        "select count(*) from codex_priority_audit where actor_ref = 'system:quota_reset'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    let ceiling_audits: i64 = sqlx::query_scalar(
        "select count(*) from codex_priority_audit where actor_ref = 'system:quota_ceiling'",
    )
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(reset_audits, 1);
    assert_eq!(ceiling_audits, 1);

    let operations: i64 = sqlx::query_scalar("select count(*) from codex_reset_operations")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        operations, 0,
        "automatic priority hold never consumes a reset card"
    );
    db.close().await;
}

#[tokio::test]
async fn policy_save_preserves_checkpoint_clears_stale_hold_and_respects_explicit_off_override() {
    let Some(db) = TestDatabase::create("priority_preserve_checkpoint").await else {
        return;
    };
    for id in ["acct_inherit", "acct_explicit_off"] {
        sqlx::query(
            "insert into provider_accounts(id,provider_kind,name,authentication_kind,provider_credentials_json,credential_revision,has_refresh_token,enabled,credential_state,credential_observed_at,created_at,updated_at) \
             values($1,'openai',$1,'oauth','{}',1,false,true,'ready',now(),now(),now())",
        )
        .bind(id)
        .execute(&db.pool)
        .await
        .unwrap();
    }
    let store = PgPriorityPolicyStore::new(db.pool.clone());
    let now = Utc::now();
    let reset_at = now + Duration::days(3);

    // 先观测有效检查点，此时尚未启用自动规则
    store
        .observe(
            "acct_inherit",
            weekly_obs(1, Some("acct_inherit:u1:ws1"), now, reset_at, 40.0),
        )
        .await
        .unwrap();
    // 显式全关覆写账号
    let explicit_off = PriorityAutoRule::default();
    store
        .update_account(
            "acct_explicit_off",
            0,
            AccountPriorityMode::Inherit,
            Some(explicit_off),
            "test",
        )
        .await
        .unwrap();

    // 全局开启自动关闭规则后，已有有效检查点的账号立即 armed，不回退到 awaiting_baseline
    store
        .update_global(
            0,
            FastMode::Enabled,
            PriorityAutoRule {
                window: PriorityAutoWindow::Weekly,
                stop_on_reset: true,
                stop_at_used_percent: None,
                auto_enable: None,
            },
            "test",
        )
        .await
        .unwrap();
    let inherited = store.account("acct_inherit").await.unwrap();
    assert!(inherited.status.armed);
    assert_eq!(inherited.status.reason, "armed");
    assert!(
        !store
            .account("acct_explicit_off")
            .await
            .unwrap()
            .effective_auto_rule
            .stop_on_reset
    );
    db.close().await;
}
