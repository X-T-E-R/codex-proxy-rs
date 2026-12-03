//! 全局和账号快速模式与双向自动调度规则的管理员 HTTP 边界

use super::*;
use crate::auth::SessionState;
use gateway_core::{
    account::FastMode,
    provider_ports::priority_policy::{
        AccountPriorityMode, AccountPriorityPolicy, GlobalPriorityPolicy, PriorityAutoHold,
        PriorityAutoRule, PriorityAutoWindow, PriorityCheckpointSummary, PriorityPolicyStatus,
    },
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GlobalUpdate {
    expected_revision: u64,
    mode: FastMode,
    auto_rule: PriorityAutoRule,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AccountUpdate {
    account_id: String,
    expected_revision: u64,
    mode: AccountPriorityMode,
    auto_rule: Option<PriorityAutoRule>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClearAccountAutoHold {
    account_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PriorityCheckpointView {
    window: PriorityAutoWindow,
    observed_at: DateTime<Utc>,
    reset_at: DateTime<Utc>,
    reset_at_display: String,
    used_percent: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PriorityPolicyStatusView {
    armed: bool,
    auto_active: bool,
    auto_hold: Option<PriorityAutoHold>,
    auto_hold_reset_at: Option<DateTime<Utc>>,
    auto_hold_at: Option<DateTime<Utc>>,
    last_observed_at: Option<DateTime<Utc>>,
    checkpoint: Option<PriorityCheckpointView>,
    reason: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountPriorityPolicyView {
    account_id: String,
    revision: u64,
    mode: AccountPriorityMode,
    auto_rule: Option<PriorityAutoRule>,
    effective_auto_rule: PriorityAutoRule,
    effective_mode: FastMode,
    global: GlobalPriorityPolicy,
    status: PriorityPolicyStatusView,
}

fn present_account_policy(
    policy: AccountPriorityPolicy,
    time: crate::time::TimePresenter,
) -> AccountPriorityPolicyView {
    let PriorityPolicyStatus {
        armed,
        auto_active,
        auto_hold,
        auto_hold_reset_at,
        auto_hold_at,
        last_observed_at,
        checkpoint,
        reason,
    } = policy.status;
    AccountPriorityPolicyView {
        account_id: policy.account_id,
        revision: policy.revision,
        mode: policy.mode,
        auto_rule: policy.auto_rule,
        effective_auto_rule: policy.effective_auto_rule,
        effective_mode: policy.effective_mode,
        global: policy.global,
        status: PriorityPolicyStatusView {
            armed,
            auto_active,
            auto_hold,
            auto_hold_reset_at,
            auto_hold_at,
            last_observed_at,
            checkpoint: checkpoint.map(|sample: PriorityCheckpointSummary| {
                PriorityCheckpointView {
                    window: sample.window,
                    observed_at: sample.observed_at,
                    reset_at_display: time.datetime(&sample.reset_at),
                    reset_at: sample.reset_at,
                    used_percent: sample.used_percent,
                }
            }),
            reason,
        },
    }
}

pub(super) fn router<S>() -> Router<S>
where
    S: SessionState + Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/admin/priority-policy", get(global::<S>))
        .route(
            "/api/admin/priority-policy/update",
            post(update_global::<S>),
        )
        .route(
            "/api/admin/priority-policy/clear-auto-holds",
            post(clear_auto_holds::<S>),
        )
        .route("/api/admin/accounts/priority-policy", get(account::<S>))
        .route(
            "/api/admin/accounts/priority-policy/update",
            post(update_account::<S>),
        )
        .route(
            "/api/admin/accounts/priority-policy/clear-auto-hold",
            post(clear_account_auto_hold::<S>),
        )
}

async fn global<S>(
    _auth: AdminAuth,
    State(state): State<S>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    let view = state
        .admin_services()
        .accounts()
        .global_priority_policy()
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(StatusCode::OK, AdminEnvelope::ok(view)))
}

async fn update_global<S>(
    auth: AdminAuth,
    State(state): State<S>,
    AdminJson(request): AdminJson<GlobalUpdate>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    let view = state
        .admin_services()
        .accounts()
        .update_global_priority_policy(
            request.expected_revision,
            request.mode,
            request.auto_rule,
            &auth.context().mutation_context(),
        )
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(StatusCode::OK, AdminEnvelope::ok(view)))
}

async fn clear_auto_holds<S>(
    auth: AdminAuth,
    State(state): State<S>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    let view = state
        .admin_services()
        .accounts()
        .clear_priority_auto_holds(&auth.context().mutation_context())
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(StatusCode::OK, AdminEnvelope::ok(view)))
}

async fn account<S>(
    _auth: AdminAuth,
    State(state): State<S>,
    AdminQuery(query): AdminQuery<AccountIdQuery>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    let id = query.into_id().map_err(map_wire_error)?;
    let time = crate::time::TimePresenter::new(state.admin_services().timezone());
    let policy = state
        .admin_services()
        .accounts()
        .account_priority_policy(&id)
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(
        StatusCode::OK,
        AdminEnvelope::ok(present_account_policy(policy, time)),
    ))
}

async fn update_account<S>(
    auth: AdminAuth,
    State(state): State<S>,
    AdminJson(request): AdminJson<AccountUpdate>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    require_account_id(&request.account_id, "accountId").map_err(map_wire_error)?;
    let id = ProviderAccountId::new(request.account_id)
        .map_err(|_| map_wire_error(WireValidationError::new("accountId")))?;
    let time = crate::time::TimePresenter::new(state.admin_services().timezone());
    let policy = state
        .admin_services()
        .accounts()
        .update_account_priority_policy(
            &id,
            request.expected_revision,
            request.mode,
            request.auto_rule,
            &auth.context().mutation_context(),
        )
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(
        StatusCode::OK,
        AdminEnvelope::ok(present_account_policy(policy, time)),
    ))
}

async fn clear_account_auto_hold<S>(
    auth: AdminAuth,
    State(state): State<S>,
    AdminJson(request): AdminJson<ClearAccountAutoHold>,
) -> Result<impl IntoResponse, AdminError>
where
    S: SessionState + Send + Sync,
{
    require_account_id(&request.account_id, "accountId").map_err(map_wire_error)?;
    let id = ProviderAccountId::new(request.account_id)
        .map_err(|_| map_wire_error(WireValidationError::new("accountId")))?;
    let time = crate::time::TimePresenter::new(state.admin_services().timezone());
    let policy = state
        .admin_services()
        .accounts()
        .clear_account_priority_auto_hold(&id, &auth.context().mutation_context())
        .await
        .map_err(map_service_error)?;
    Ok(AdminResponse::new(
        StatusCode::OK,
        AdminEnvelope::ok(present_account_policy(policy, time)),
    ))
}
