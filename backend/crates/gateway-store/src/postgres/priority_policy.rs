//! 快速模式配置、双向自动规则、检查点 CAS 与系统审计的 PostgreSQL 适配

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use gateway_core::{account::FastMode, provider_ports::priority_policy::*};
use sqlx::{PgPool, Row};

pub struct PgPriorityPolicyStore {
    pool: PgPool,
}

impl PgPriorityPolicyStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn unavailable(_: sqlx::Error) -> PriorityPolicyError {
    PriorityPolicyError::Unavailable
}

fn parse_account_mode(value: &str) -> Result<AccountPriorityMode, PriorityPolicyError> {
    AccountPriorityMode::parse(value).ok_or(PriorityPolicyError::Unavailable)
}

fn parse_auto_rule(value: serde_json::Value) -> Result<PriorityAutoRule, PriorityPolicyError> {
    serde_json::from_value(value).map_err(|_| PriorityPolicyError::Unavailable)
}

fn parse_optional_auto_rule(
    value: Option<serde_json::Value>,
) -> Result<Option<PriorityAutoRule>, PriorityPolicyError> {
    value.map(parse_auto_rule).transpose()
}

fn parse_optional_auto_hold(
    value: Option<&str>,
) -> Result<Option<PriorityAutoHold>, PriorityPolicyError> {
    value
        .map(|raw| PriorityAutoHold::parse(raw).ok_or(PriorityPolicyError::Unavailable))
        .transpose()
}

fn parse_optional_checkpoint(
    value: Option<serde_json::Value>,
) -> Result<Option<PriorityAccountCheckpoint>, PriorityPolicyError> {
    value
        .map(serde_json::from_value::<PriorityAccountCheckpoint>)
        .transpose()
        .map_err(|_| PriorityPolicyError::Unavailable)
}

/// 从账号分页或单账号联合查询行构造快速模式摘要，与运行态共享同一纯解析函数
pub(crate) fn priority_summary_from_joined_row(
    row: &sqlx::postgres::PgRow,
    provider_kind: &str,
    authentication_kind: &str,
    now: DateTime<Utc>,
) -> Result<Option<AccountPrioritySummary>, PriorityPolicyError> {
    if provider_kind != "openai" || authentication_kind != "oauth" {
        return Ok(None);
    }
    let global_mode = FastMode::parse(row.try_get("priority_global_mode").map_err(unavailable)?)
        .ok_or(PriorityPolicyError::Unavailable)?;
    let global_auto_rule = parse_auto_rule(
        row.try_get("priority_global_auto_rule")
            .map_err(unavailable)?,
    )?;
    let global = GlobalPriorityPolicy {
        revision: 0,
        mode: global_mode,
        auto_rule: global_auto_rule,
        active_auto_hold_count: 0,
    };
    let account_mode = parse_account_mode(
        row.try_get::<Option<&str>, _>("priority_mode")
            .map_err(unavailable)?
            .unwrap_or("inherit"),
    )?;
    let account_auto_rule =
        parse_optional_auto_rule(row.try_get("priority_auto_rule").map_err(unavailable)?)?;
    let runtime_state = PriorityRuntimeState {
        auto_hold: parse_optional_auto_hold(
            row.try_get("priority_auto_hold").map_err(unavailable)?,
        )?,
        auto_hold_reset_at: row
            .try_get("priority_auto_hold_reset_at")
            .map_err(unavailable)?,
        auto_hold_at: row.try_get("priority_auto_hold_at").map_err(unavailable)?,
        checkpoint: parse_optional_checkpoint(
            row.try_get("priority_checkpoint").map_err(unavailable)?,
        )?,
    };
    Ok(Some(summarize_account_priority(
        now,
        &global,
        account_mode,
        account_auto_rule.as_ref(),
        &runtime_state,
    )))
}

#[async_trait]
impl PriorityPolicyStore for PgPriorityPolicyStore {
    async fn global(&self) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        let row = sqlx::query(
            "select g.revision, g.mode, g.auto_rule, \
                    (select count(*)::bigint from codex_priority_accounts where auto_hold is not null) as active_auto_hold_count \
               from codex_priority_global g \
              where g.id = 1",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(unavailable)?;
        Ok(GlobalPriorityPolicy {
            revision: u64::try_from(row.get::<i64, _>("revision"))
                .map_err(|_| PriorityPolicyError::Unavailable)?,
            mode: FastMode::parse(row.get("mode")).ok_or(PriorityPolicyError::Unavailable)?,
            auto_rule: parse_auto_rule(row.get("auto_rule"))?,
            active_auto_hold_count: u64::try_from(row.get::<i64, _>("active_auto_hold_count"))
                .unwrap_or(0),
        })
    }

    async fn update_global(
        &self,
        expected: u64,
        mode: FastMode,
        auto_rule: PriorityAutoRule,
        actor: &str,
    ) -> Result<GlobalPriorityPolicy, PriorityPolicyError> {
        auto_rule.validate()?;
        let expected = i64::try_from(expected).map_err(|_| PriorityPolicyError::Conflict)?;
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let current = sqlx::query(
            "select revision, auto_rule from codex_priority_global where id = 1 for update",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if current.get::<i64, _>("revision") != expected {
            return Err(PriorityPolicyError::Conflict);
        }
        let previous_rule = parse_auto_rule(current.get("auto_rule"))?;
        let row = sqlx::query(
            "update codex_priority_global \
                set revision = revision + 1, \
                    mode = $2, \
                    auto_rule = $3, \
                    auto_off_on_quota_reset = $4, \
                    updated_at = clock_timestamp() \
              where id = 1 and revision = $1 \
              returning revision",
        )
        .bind(expected)
        .bind(mode.as_str())
        .bind(sqlx::types::Json(&auto_rule))
        .bind(auto_rule.stop_on_reset)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(PriorityPolicyError::Conflict)?;
        let revision: i64 = row.get("revision");
        // 全局自动规则变更时清理继承账号的旧自动暂停，保留既有有效检查点以便立即就绪
        if previous_rule != auto_rule {
            sqlx::query(
                "update codex_priority_accounts \
                    set auto_hold = null, \
                        auto_hold_reset_at = null, \
                        auto_hold_at = null, \
                        reason = case when mode = 'inherit' then 'off' else reason end, \
                        updated_at = clock_timestamp() \
                  where auto_rule is null \
                    and auto_hold is not null",
            )
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        sqlx::query(
            "insert into codex_priority_audit(revision, actor_ref, details) values($1, $2, $3)",
        )
        .bind(revision)
        .bind(actor)
        .bind(serde_json::json!({ "mode": mode, "autoRule": &auto_rule }))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        let active_auto_hold_count: i64 = sqlx::query_scalar(
            "select count(*)::bigint from codex_priority_accounts where auto_hold is not null",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(GlobalPriorityPolicy {
            revision: u64::try_from(revision).map_err(|_| PriorityPolicyError::Unavailable)?,
            mode,
            auto_rule,
            active_auto_hold_count: u64::try_from(active_auto_hold_count).unwrap_or(0),
        })
    }

    async fn clear_auto_holds(
        &self,
        actor: &str,
    ) -> Result<ClearAutoHoldsResult, PriorityPolicyError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let global_revision: i64 =
            sqlx::query_scalar("select revision from codex_priority_global where id = 1 for share")
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        // 仅清理自动暂停锁，绝不改动手工禁用（mode = 'disabled'）账号
        let cleared = sqlx::query(
            "update codex_priority_accounts \
                set auto_hold = null, \
                    auto_hold_reset_at = null, \
                    auto_hold_at = null, \
                    reason = case when mode = 'inherit' then 'off' else reason end, \
                    updated_at = clock_timestamp() \
              where auto_hold is not null",
        )
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?
        .rows_affected();
        sqlx::query(
            "insert into codex_priority_audit(revision, actor_ref, details) values($1, $2, $3)",
        )
        .bind(global_revision)
        .bind(actor)
        .bind(serde_json::json!({ "action": "clear_auto_holds", "clearedCount": cleared }))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(ClearAutoHoldsResult {
            cleared_count: cleared,
        })
    }

    async fn account(&self, id: &str) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        let row = sqlx::query(
            "select g.mode as global_mode, \
                    g.revision as global_revision, \
                    g.auto_rule as global_auto_rule, \
                    (select count(*)::bigint from codex_priority_accounts where auto_hold is not null) as active_auto_hold_count, \
                    p.revision, \
                    p.mode, \
                    p.auto_rule, \
                    p.auto_hold, \
                    p.auto_hold_reset_at, \
                    p.auto_hold_at, \
                    p.checkpoint \
               from provider_accounts a \
               cross join codex_priority_global g \
               left join codex_priority_accounts p on p.account_id = a.id \
              where a.id = $1 \
                and a.provider_kind = 'openai' \
                and a.authentication_kind = 'oauth' \
                and g.id = 1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(unavailable)?
        .ok_or(PriorityPolicyError::NotFound)?;

        let global = GlobalPriorityPolicy {
            revision: u64::try_from(row.get::<i64, _>("global_revision"))
                .map_err(|_| PriorityPolicyError::Unavailable)?,
            mode: FastMode::parse(row.get("global_mode"))
                .ok_or(PriorityPolicyError::Unavailable)?,
            auto_rule: parse_auto_rule(row.get("global_auto_rule"))?,
            active_auto_hold_count: u64::try_from(row.get::<i64, _>("active_auto_hold_count"))
                .unwrap_or(0),
        };
        let account_mode =
            parse_account_mode(row.get::<Option<&str>, _>("mode").unwrap_or("inherit"))?;
        let auto_rule = parse_optional_auto_rule(row.get("auto_rule"))?;
        let runtime_state = PriorityRuntimeState {
            auto_hold: parse_optional_auto_hold(row.get("auto_hold"))?,
            auto_hold_reset_at: row.get("auto_hold_reset_at"),
            auto_hold_at: row.get("auto_hold_at"),
            checkpoint: parse_optional_checkpoint(row.get("checkpoint"))?,
        };
        let revision = u64::try_from(row.get::<Option<i64>, _>("revision").unwrap_or(0))
            .map_err(|_| PriorityPolicyError::Unavailable)?;
        Ok(build_account_priority_policy(
            Utc::now(),
            id,
            revision,
            global,
            account_mode,
            auto_rule,
            &runtime_state,
        ))
    }

    async fn update_account(
        &self,
        id: &str,
        expected: u64,
        mode: AccountPriorityMode,
        auto_rule: Option<PriorityAutoRule>,
        actor: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        if let Some(rule) = &auto_rule {
            rule.validate()?;
        }
        let expected = i64::try_from(expected).map_err(|_| PriorityPolicyError::Conflict)?;
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let _: i64 =
            sqlx::query_scalar("select revision from codex_priority_global where id = 1 for share")
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        let supported: Option<String> = sqlx::query_scalar(
            "select id from provider_accounts \
              where id = $1 and provider_kind = 'openai' and authentication_kind = 'oauth' \
                for share",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        supported.ok_or(PriorityPolicyError::NotFound)?;
        sqlx::query(
            "insert into codex_priority_accounts(account_id) values($1) on conflict do nothing",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        // 保存策略时保留已有有效 checkpoint 与原始时间，仅清除过期的 auto_hold
        let row = sqlx::query(
            "update codex_priority_accounts \
                set revision = revision + 1, \
                    mode = $3, \
                    auto_rule = $4, \
                    auto_off_on_quota_reset = $5, \
                    auto_hold = null, \
                    auto_hold_reset_at = null, \
                    auto_hold_at = null, \
                    reason = case when $3 = 'inherit' then 'off' else 'manual' end, \
                    updated_at = clock_timestamp() \
              where account_id = $1 and revision = $2 \
              returning revision",
        )
        .bind(id)
        .bind(expected)
        .bind(mode.as_str())
        .bind(auto_rule.as_ref().map(sqlx::types::Json))
        .bind(auto_rule.as_ref().map(|rule| rule.stop_on_reset))
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(PriorityPolicyError::Conflict)?;
        sqlx::query(
            "insert into codex_priority_audit(account_id, revision, actor_ref, details) \
             values($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(row.get::<i64, _>("revision"))
        .bind(actor)
        .bind(serde_json::json!({ "mode": mode, "autoRule": &auto_rule }))
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        self.account(id).await
    }

    async fn clear_account_auto_hold(
        &self,
        id: &str,
        actor: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        let _: i64 =
            sqlx::query_scalar("select revision from codex_priority_global where id = 1 for share")
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        let supported: Option<String> = sqlx::query_scalar(
            "select id from provider_accounts \
              where id = $1 and provider_kind = 'openai' and authentication_kind = 'oauth' \
                for share",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        supported.ok_or(PriorityPolicyError::NotFound)?;
        let cleared_revision: Option<i64> = sqlx::query_scalar(
            "update codex_priority_accounts \
                set auto_hold = null, \
                    auto_hold_reset_at = null, \
                    auto_hold_at = null, \
                    reason = case when mode = 'inherit' then 'off' else reason end, \
                    updated_at = clock_timestamp() \
              where account_id = $1 and auto_hold is not null \
              returning revision",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if let Some(revision) = cleared_revision {
            sqlx::query(
                "insert into codex_priority_audit(account_id, revision, actor_ref, details) \
                 values($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(revision)
            .bind(actor)
            .bind(serde_json::json!({ "action": "clear_auto_hold" }))
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        tx.commit().await.map_err(unavailable)?;
        self.account(id).await
    }

    async fn resolve(&self, id: &str, group: FastMode) -> Result<FastMode, PriorityPolicyError> {
        let row = sqlx::query(
            "select g.mode as global_mode, \
                    g.auto_rule as global_auto_rule, \
                    p.mode, \
                    p.auto_rule, \
                    p.auto_hold, \
                    p.auto_hold_reset_at, \
                    p.auto_hold_at, \
                    p.checkpoint \
               from codex_priority_global g \
               left join codex_priority_accounts p on p.account_id = $1 \
              where g.id = 1",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .map_err(unavailable)?;
        let global = GlobalPriorityPolicy {
            revision: 0,
            mode: FastMode::parse(row.get("global_mode"))
                .ok_or(PriorityPolicyError::Unavailable)?,
            auto_rule: parse_auto_rule(row.get("global_auto_rule"))?,
            active_auto_hold_count: 0,
        };
        let account_mode =
            parse_account_mode(row.get::<Option<&str>, _>("mode").unwrap_or("inherit"))?;
        let account_auto_rule = parse_optional_auto_rule(row.get("auto_rule"))?;
        let effective_rule = account_auto_rule.as_ref().unwrap_or(&global.auto_rule);
        let runtime_state = PriorityRuntimeState {
            auto_hold: parse_optional_auto_hold(row.get("auto_hold"))?,
            auto_hold_reset_at: row.get("auto_hold_reset_at"),
            auto_hold_at: row.get("auto_hold_at"),
            checkpoint: parse_optional_checkpoint(row.get("checkpoint"))?,
        };
        Ok(resolve_effective_mode(
            Utc::now(),
            group,
            &global,
            account_mode,
            effective_rule,
            &runtime_state,
        ))
    }

    async fn observe(
        &self,
        id: &str,
        observation: PriorityQuotaObservation,
    ) -> Result<(), PriorityPolicyError> {
        if observation.windows.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        // 全局、凭据、账号配置采用同一锁顺序，写时校验当前凭据版本防止陈旧覆盖
        let global =
            sqlx::query("select auto_rule from codex_priority_global where id = 1 for share")
                .fetch_one(&mut *tx)
                .await
                .map_err(unavailable)?;
        let global_auto_rule = parse_auto_rule(global.get("auto_rule"))?;
        let revision: Option<i64> = sqlx::query_scalar(
            "select credential_revision from provider_accounts \
              where id = $1 and provider_kind = 'openai' and authentication_kind = 'oauth' \
                for share",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if revision.and_then(|value| u64::try_from(value).ok())
            != Some(observation.credential_revision)
        {
            return Ok(());
        }
        let has_owner = observation
            .owner_key
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty());
        let mut row = sqlx::query(
            "select revision, mode, auto_rule, auto_hold, auto_hold_reset_at, auto_hold_at, checkpoint \
               from codex_priority_accounts \
              where account_id = $1 \
                for update",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if row.is_none() && has_owner {
            sqlx::query(
                "insert into codex_priority_accounts(account_id) values($1) on conflict do nothing",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            row = sqlx::query(
                "select revision, mode, auto_rule, auto_hold, auto_hold_reset_at, auto_hold_at, checkpoint \
                   from codex_priority_accounts \
                  where account_id = $1 \
                    for update",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        let Some(row) = row else {
            return Ok(());
        };
        let policy_revision: i64 = row.get("revision");
        let account_mode = parse_account_mode(row.get("mode"))?;
        let account_auto_rule = parse_optional_auto_rule(row.get("auto_rule"))?;
        let effective_rule = account_auto_rule.as_ref().unwrap_or(&global_auto_rule);
        let runtime_state = PriorityRuntimeState {
            auto_hold: parse_optional_auto_hold(row.get("auto_hold"))?,
            auto_hold_reset_at: row.get("auto_hold_reset_at"),
            auto_hold_at: row.get("auto_hold_at"),
            checkpoint: parse_optional_checkpoint(row.get("checkpoint"))?,
        };
        let PriorityObservationOutcome::Update(transition) =
            evaluate_observation(account_mode, effective_rule, &runtime_state, &observation)
        else {
            return Ok(());
        };
        // 后台配额观测只推进检查点与 auto_hold，绝不递增管理员 CAS revision
        sqlx::query(
            "update codex_priority_accounts \
                set checkpoint = $2, \
                    auto_hold = $3, \
                    auto_hold_reset_at = $4, \
                    auto_hold_at = $5, \
                    last_auto_off_at = coalesce($5, last_auto_off_at), \
                    reason = $6 \
              where account_id = $1",
        )
        .bind(id)
        .bind(
            transition
                .next_state
                .checkpoint
                .as_ref()
                .map(sqlx::types::Json),
        )
        .bind(
            transition
                .next_state
                .auto_hold
                .map(PriorityAutoHold::as_str),
        )
        .bind(transition.next_state.auto_hold_reset_at)
        .bind(transition.next_state.auto_hold_at)
        .bind(&transition.reason)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        for trigger in &transition.audits {
            sqlx::query(
                "insert into codex_priority_audit(account_id, revision, actor_ref, details) \
                 values($1, $2, $3, $4)",
            )
            .bind(id)
            .bind(policy_revision)
            .bind(trigger.actor_ref())
            .bind(serde_json::json!({
                "previousCheckpoint": &runtime_state.checkpoint,
                "currentCheckpoint": &transition.next_state.checkpoint,
                "autoHold": transition.next_state.auto_hold,
                "autoHoldResetAt": transition.next_state.auto_hold_reset_at,
            }))
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        }
        tx.commit().await.map_err(unavailable)
    }
}
