//! 统一配额快照到快速模式代次观察的投影与发送前配置解析

use super::*;
use crate::credential::CODEX_AUTHENTICATION_KIND_OAUTH;
use chrono::{DateTime, Utc};
use gateway_core::{account::FastMode, provider_ports::priority_policy::*};

/// 从账号完整上游身份生成非空 owner_key；缺失 user 或 workspace 任一标识时返回 None
pub(crate) fn priority_owner_key(account: &ProviderAccount) -> Option<String> {
    let user_id = account
        .upstream_user_id()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let workspace_id = account
        .upstream_account_id()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    Some(format!(
        "{}:{}:{}",
        account.id().as_str(),
        user_id,
        workspace_id
    ))
}

fn build_priority_observation(
    account: &ProviderAccount,
    snapshot: &CodexAccountQuotaSnapshot,
) -> Option<PriorityQuotaObservation> {
    let observed_at = DateTime::<Utc>::from(snapshot.observed_at());
    let windows: Vec<PriorityWindowObservation> = snapshot
        .windows()
        .iter()
        .filter(|window| window.is_account_wide())
        .filter_map(|window| {
            let target_window = match window.kind() {
                CodexQuotaWindowKind::Weekly => PriorityAutoWindow::Weekly,
                CodexQuotaWindowKind::ShortTerm => PriorityAutoWindow::Primary5h,
                CodexQuotaWindowKind::Monthly | CodexQuotaWindowKind::Other => return None,
            };
            let seconds = window.window_seconds().filter(|seconds| *seconds > 0)?;
            let used_percent = window
                .used_percent()
                .filter(|used| used.is_finite() && (0.0..=100.0).contains(used))?;
            let reset_at = window.reset_at()?;
            if reset_at <= observed_at {
                return None;
            }
            let duplicate = snapshot
                .windows()
                .iter()
                .filter(|other| {
                    other.is_account_wide()
                        && other.source() == window.source()
                        && other.window_seconds() == Some(seconds)
                })
                .count()
                > 1;
            let key = if duplicate {
                format!("{}:{}:{:?}", window.source(), seconds, window.role())
            } else {
                format!("{}:{}", window.source(), seconds)
            };
            Some(PriorityWindowObservation {
                window: target_window,
                key,
                reset_at,
                used_percent,
            })
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    Some(PriorityQuotaObservation {
        credential_revision: snapshot.credential_revision().get(),
        owner_key: priority_owner_key(account),
        observed_at,
        windows,
    })
}

impl CodexCredentialQuotaService {
    #[must_use]
    pub fn with_priority_policy(mut self, store: Option<Arc<dyn PriorityPolicyStore>>) -> Self {
        self.priority_policy = store;
        self
    }

    pub(crate) async fn resolve_priority(
        &self,
        account: &ProviderAccount,
        group: FastMode,
    ) -> Result<FastMode, PriorityPolicyError> {
        // 新配置仅管理 OAuth，其他认证方式继续原请求/分组合同，不进入不支持的 Store 读取
        if account.authentication_kind() != CODEX_AUTHENTICATION_KIND_OAUTH {
            return Ok(group);
        }
        match self.priority_policy.as_ref() {
            Some(store) => store.resolve(account.id().as_str(), group).await,
            None => Ok(group),
        }
    }

    /// 仅投影真实观测到的全账号周/5h 窗口，不做跨窗口静默回退
    pub(super) async fn observe_priority(
        &self,
        account: &ProviderAccount,
        snapshot: &CodexAccountQuotaSnapshot,
    ) {
        let Some(store) = self.priority_policy.as_ref() else {
            return;
        };
        let Some(observation) = build_priority_observation(account, snapshot) else {
            return;
        };
        if let Err(error) = store
            .observe(snapshot.account_id().as_str(), observation)
            .await
        {
            tracing::warn!(
                account_id = snapshot.account_id().as_str(),
                error = %error,
                "OpenAI priority quota observation was not persisted"
            );
        }
    }

    /// 被动响应路径通过有界后台任务落库快速模式检查点，绝不阻塞推理终态交付
    pub(super) fn enqueue_passive_priority_observation(
        &self,
        account: &ProviderAccount,
        snapshot: &CodexAccountQuotaSnapshot,
    ) {
        let Some(store) = self.priority_policy.as_ref().map(Arc::clone) else {
            return;
        };
        let Some(observation) = build_priority_observation(account, snapshot) else {
            return;
        };
        let Ok(permit) = self.priority_observe_permits.clone().try_acquire_owned() else {
            tracing::warn!(
                account_id = snapshot.account_id().as_str(),
                "OpenAI passive priority observation dropped because background queue is full"
            );
            return;
        };
        let account_id = snapshot.account_id().as_str().to_owned();
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(error) = store.observe(&account_id, observation).await {
                tracing::warn!(
                    account_id = %account_id,
                    error = %error,
                    "OpenAI passive priority quota observation was not persisted"
                );
            }
        });
    }
}
