//! 全局与账号快速模式、双向自动调度规则、配额代次观测与运行态解析的中立合同

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::account::FastMode;

/// 账号级快速模式：继承全局或显式手工指定四档之一
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountPriorityMode {
    #[default]
    Inherit,
    Default,
    Enabled,
    Ultrafast,
    Disabled,
}

impl AccountPriorityMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Default => "default",
            Self::Enabled => "enabled",
            Self::Ultrafast => "ultrafast",
            Self::Disabled => "disabled",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "inherit" => Some(Self::Inherit),
            "default" => Some(Self::Default),
            "enabled" => Some(Self::Enabled),
            "ultrafast" => Some(Self::Ultrafast),
            "disabled" => Some(Self::Disabled),
            _ => None,
        }
    }

    #[must_use]
    pub const fn manual_fast_mode(self) -> Option<FastMode> {
        match self {
            Self::Inherit => None,
            Self::Default => Some(FastMode::Default),
            Self::Enabled => Some(FastMode::Enabled),
            Self::Ultrafast => Some(FastMode::Ultrafast),
            Self::Disabled => Some(FastMode::Disabled),
        }
    }
}

/// 自动调度评估绑定的额度窗口类型；不做跨窗口静默回退
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PriorityAutoWindow {
    #[default]
    #[serde(rename = "weekly")]
    Weekly,
    #[serde(rename = "5h")]
    Primary5h,
}

impl PriorityAutoWindow {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Weekly => "weekly",
            Self::Primary5h => "5h",
        }
    }

    /// 临近重置窗口的合法提前小时数上限
    #[must_use]
    pub const fn max_lead_hours(self) -> u32 {
        match self {
            Self::Weekly => 167,
            Self::Primary5h => 4,
        }
    }
}

/// 临近重置富余自动开启规则
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriorityAutoEnableRule {
    pub target_mode: FastMode,
    pub lead_hours: u32,
    pub max_used_percent: u8,
}

/// 全局默认或账号覆写的双向自动快速模式规则
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PriorityAutoRule {
    #[serde(default)]
    pub window: PriorityAutoWindow,
    #[serde(default)]
    pub stop_on_reset: bool,
    #[serde(default)]
    pub stop_at_used_percent: Option<u8>,
    #[serde(default)]
    pub auto_enable: Option<PriorityAutoEnableRule>,
}

impl PriorityAutoRule {
    /// 校验窗口提前量、阈值边界与跨字段防抖约束
    pub fn validate(&self) -> Result<(), PriorityPolicyError> {
        if let Some(stop_at) = self.stop_at_used_percent
            && !(1..=100).contains(&stop_at)
        {
            return Err(PriorityPolicyError::Invalid);
        }
        if let Some(enable) = &self.auto_enable {
            if !matches!(enable.target_mode, FastMode::Enabled | FastMode::Ultrafast) {
                return Err(PriorityPolicyError::Invalid);
            }
            if !(1..=self.window.max_lead_hours()).contains(&enable.lead_hours) {
                return Err(PriorityPolicyError::Invalid);
            }
            if !(1..=100).contains(&enable.max_used_percent) {
                return Err(PriorityPolicyError::Invalid);
            }
            if let Some(stop_at) = self.stop_at_used_percent
                && enable.max_used_percent > stop_at
            {
                return Err(PriorityPolicyError::Invalid);
            }
        }
        Ok(())
    }

    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.stop_on_reset || self.stop_at_used_percent.is_some() || self.auto_enable.is_some()
    }
}

/// 自动调度写入的运行态暂停锁，独立于管理员手工 mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriorityAutoHold {
    QuotaReset,
    QuotaCeiling,
}

impl PriorityAutoHold {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::QuotaReset => "quota_reset",
            Self::QuotaCeiling => "quota_ceiling",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "quota_reset" => Some(Self::QuotaReset),
            "quota_ceiling" => Some(Self::QuotaCeiling),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalPriorityPolicy {
    pub revision: u64,
    pub mode: FastMode,
    pub auto_rule: PriorityAutoRule,
    pub active_auto_hold_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityWindowObservation {
    pub window: PriorityAutoWindow,
    pub key: String,
    pub reset_at: DateTime<Utc>,
    pub used_percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityQuotaObservation {
    pub credential_revision: u64,
    pub owner_key: Option<String>,
    pub observed_at: DateTime<Utc>,
    pub windows: Vec<PriorityWindowObservation>,
}

/// 单个已观测窗口的持久化检查点，各自保留真实采集时刻
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityWindowCheckpoint {
    pub window: PriorityAutoWindow,
    pub key: String,
    pub observed_at: DateTime<Utc>,
    pub reset_at: DateTime<Utc>,
    pub used_percent: f64,
}

/// 账号级持久化配额检查点，绑定稳定上游身份 owner_key
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityAccountCheckpoint {
    pub owner_key: String,
    pub observed_at: DateTime<Utc>,
    #[serde(default)]
    pub windows: Vec<PriorityWindowCheckpoint>,
}

impl PriorityAccountCheckpoint {
    #[must_use]
    pub fn window(&self, target: PriorityAutoWindow) -> Option<&PriorityWindowCheckpoint> {
        self.windows.iter().find(|entry| entry.window == target)
    }
}

/// 账号的自动调度运行态事实，与管理员手工 mode 解耦
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityRuntimeState {
    pub auto_hold: Option<PriorityAutoHold>,
    pub auto_hold_reset_at: Option<DateTime<Utc>>,
    pub auto_hold_at: Option<DateTime<Utc>>,
    pub checkpoint: Option<PriorityAccountCheckpoint>,
}

/// 一次无副作用解析得到的完整决策结论
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriorityResolution {
    pub effective_mode: FastMode,
    pub auto_active: bool,
    pub hold_active: Option<PriorityAutoHold>,
}

/// 确认同窗口自然跨代：不要求跨样本 credential_revision 相等，也不凭用量下降猜重置
#[must_use]
pub fn confirmed_rollover(
    previous: &PriorityWindowCheckpoint,
    next: &PriorityWindowObservation,
    next_observed_at: DateTime<Utc>,
) -> bool {
    previous.window == next.window
        && previous.key == next.key
        && is_valid_percent(previous.used_percent)
        && is_valid_percent(next.used_percent)
        && next_observed_at > previous.observed_at
        && next_observed_at >= previous.reset_at
        && next.reset_at > previous.reset_at + Duration::seconds(2)
}

/// 纯函数确定性解析生效快速模式，请求路径零写库
#[must_use]
pub fn resolve_priority_decision(
    now: DateTime<Utc>,
    group_mode: FastMode,
    global: &GlobalPriorityPolicy,
    account_mode: AccountPriorityMode,
    effective_rule: &PriorityAutoRule,
    runtime_state: &PriorityRuntimeState,
) -> PriorityResolution {
    // 1. 授权分组禁用为硬上限
    if matches!(group_mode, FastMode::Disabled) {
        return PriorityResolution {
            effective_mode: FastMode::Disabled,
            auto_active: false,
            hold_active: None,
        };
    }
    // 2. 账号显式手工档位始终优先，不受自动调度状态影响
    if let Some(manual) = account_mode.manual_fast_mode() {
        return PriorityResolution {
            effective_mode: manual,
            auto_active: false,
            hold_active: None,
        };
    }
    // 3. 继承模式先受全局禁用约束
    if matches!(global.mode, FastMode::Disabled) {
        return PriorityResolution {
            effective_mode: FastMode::Disabled,
            auto_active: false,
            hold_active: None,
        };
    }
    if runtime_state.auto_hold == Some(PriorityAutoHold::QuotaCeiling) {
        return PriorityResolution {
            effective_mode: FastMode::Disabled,
            auto_active: false,
            hold_active: Some(PriorityAutoHold::QuotaCeiling),
        };
    }
    if let Some(auto_mode) = late_window_surplus_target(now, effective_rule, runtime_state) {
        return PriorityResolution {
            effective_mode: auto_mode,
            auto_active: true,
            hold_active: None,
        };
    }
    if runtime_state.auto_hold == Some(PriorityAutoHold::QuotaReset) {
        return PriorityResolution {
            effective_mode: FastMode::Disabled,
            auto_active: false,
            hold_active: Some(PriorityAutoHold::QuotaReset),
        };
    }
    let fallback = if global.mode != FastMode::Default {
        global.mode
    } else {
        group_mode
    };
    PriorityResolution {
        effective_mode: fallback,
        auto_active: false,
        hold_active: None,
    }
}

/// 纯函数解析最终生效的 FastMode
#[must_use]
pub fn resolve_effective_mode(
    now: DateTime<Utc>,
    group_mode: FastMode,
    global: &GlobalPriorityPolicy,
    account_mode: AccountPriorityMode,
    effective_rule: &PriorityAutoRule,
    runtime_state: &PriorityRuntimeState,
) -> FastMode {
    resolve_priority_decision(
        now,
        group_mode,
        global,
        account_mode,
        effective_rule,
        runtime_state,
    )
    .effective_mode
}

fn late_window_surplus_target(
    now: DateTime<Utc>,
    effective_rule: &PriorityAutoRule,
    runtime_state: &PriorityRuntimeState,
) -> Option<FastMode> {
    let enable = effective_rule.auto_enable.as_ref()?;
    if !matches!(enable.target_mode, FastMode::Enabled | FastMode::Ultrafast)
        || !(1..=effective_rule.window.max_lead_hours()).contains(&enable.lead_hours)
        || !(1..=100).contains(&enable.max_used_percent)
    {
        return None;
    }
    let sample = runtime_state
        .checkpoint
        .as_ref()?
        .window(effective_rule.window)?;
    if !is_valid_percent(sample.used_percent) || sample.reset_at <= now {
        return None;
    }
    if runtime_state.auto_hold == Some(PriorityAutoHold::QuotaReset)
        && let Some(hold_reset_at) = runtime_state.auto_hold_reset_at
        && sample.reset_at < hold_reset_at
    {
        return None;
    }
    let remaining = sample.reset_at - now;
    if remaining <= Duration::hours(i64::from(enable.lead_hours))
        && sample.used_percent < f64::from(enable.max_used_percent)
    {
        Some(enable.target_mode)
    } else {
        None
    }
}

/// 后台观测触发的系统审计原因
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriorityAuditTrigger {
    QuotaReset,
    QuotaCeiling,
}

impl PriorityAuditTrigger {
    #[must_use]
    pub const fn actor_ref(self) -> &'static str {
        match self {
            Self::QuotaReset => "system:quota_reset",
            Self::QuotaCeiling => "system:quota_ceiling",
        }
    }
}

/// 一次观测推进后的持久化状态迁移结果
#[derive(Debug, Clone, PartialEq)]
pub struct PriorityObservationTransition {
    pub next_state: PriorityRuntimeState,
    pub audits: Vec<PriorityAuditTrigger>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PriorityObservationOutcome {
    Ignore,
    Update(PriorityObservationTransition),
}

/// 在行锁内纯函数推进检查点与自动暂停状态，不修改管理员 revision 与手工 mode
#[must_use]
pub fn evaluate_observation(
    account_mode: AccountPriorityMode,
    effective_rule: &PriorityAutoRule,
    current_state: &PriorityRuntimeState,
    observation: &PriorityQuotaObservation,
) -> PriorityObservationOutcome {
    let valid_windows: Vec<&PriorityWindowObservation> = observation
        .windows
        .iter()
        .filter(|window| {
            is_valid_percent(window.used_percent) && window.reset_at > observation.observed_at
        })
        .collect();
    if valid_windows.is_empty() {
        return PriorityObservationOutcome::Ignore;
    }

    let owner_key = observation
        .owner_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    // 缺失上游身份时不得触发重置，同时清掉旧检查点避免跨身份串台
    let Some(owner_key) = owner_key else {
        if current_state.checkpoint.is_none() {
            return PriorityObservationOutcome::Ignore;
        }
        let mut next_state = current_state.clone();
        next_state.checkpoint = None;
        return PriorityObservationOutcome::Update(PriorityObservationTransition {
            reason: stored_reason(account_mode, effective_rule, &next_state),
            next_state,
            audits: Vec::new(),
        });
    };

    let mut next_state = current_state.clone();
    let mut target_window_updated = false;
    let mut target_window_rolled_over = false;

    match current_state.checkpoint.as_ref() {
        Some(previous) if previous.owner_key == owner_key => {
            let mut next_windows = previous.windows.clone();
            let mut any_updated = false;
            for incoming in &valid_windows {
                if let Some(existing) = next_windows
                    .iter_mut()
                    .find(|entry| entry.window == incoming.window)
                {
                    // 拒绝更旧时刻或更旧 reset_at，防止延迟样本回退检查点
                    if observation.observed_at <= existing.observed_at
                        || incoming.reset_at < existing.reset_at
                    {
                        continue;
                    }
                    let rolled_over =
                        confirmed_rollover(existing, incoming, observation.observed_at);
                    *existing = PriorityWindowCheckpoint {
                        window: incoming.window,
                        key: incoming.key.clone(),
                        observed_at: observation.observed_at,
                        reset_at: incoming.reset_at,
                        used_percent: incoming.used_percent,
                    };
                    any_updated = true;
                    if incoming.window == effective_rule.window {
                        target_window_updated = true;
                        target_window_rolled_over = rolled_over;
                    }
                } else {
                    next_windows.push(PriorityWindowCheckpoint {
                        window: incoming.window,
                        key: incoming.key.clone(),
                        observed_at: observation.observed_at,
                        reset_at: incoming.reset_at,
                        used_percent: incoming.used_percent,
                    });
                    any_updated = true;
                    if incoming.window == effective_rule.window {
                        target_window_updated = true;
                    }
                }
            }
            if !any_updated {
                return PriorityObservationOutcome::Ignore;
            }
            next_state.checkpoint = Some(PriorityAccountCheckpoint {
                owner_key: owner_key.to_owned(),
                observed_at: previous.observed_at.max(observation.observed_at),
                windows: next_windows,
            });
        }
        other => {
            // 首次建基线或上游身份已更换：替换基线但不触发 reset
            if other.is_some() {
                next_state.auto_hold = None;
                next_state.auto_hold_reset_at = None;
                next_state.auto_hold_at = None;
            }
            let mut deduped: Vec<PriorityWindowCheckpoint> =
                Vec::with_capacity(valid_windows.len());
            for incoming in &valid_windows {
                if let Some(existing) = deduped
                    .iter_mut()
                    .find(|entry| entry.window == incoming.window)
                {
                    *existing = PriorityWindowCheckpoint {
                        window: incoming.window,
                        key: incoming.key.clone(),
                        observed_at: observation.observed_at,
                        reset_at: incoming.reset_at,
                        used_percent: incoming.used_percent,
                    };
                } else {
                    deduped.push(PriorityWindowCheckpoint {
                        window: incoming.window,
                        key: incoming.key.clone(),
                        observed_at: observation.observed_at,
                        reset_at: incoming.reset_at,
                        used_percent: incoming.used_percent,
                    });
                }
                if incoming.window == effective_rule.window {
                    target_window_updated = true;
                }
            }
            next_state.checkpoint = Some(PriorityAccountCheckpoint {
                owner_key: owner_key.to_owned(),
                observed_at: observation.observed_at,
                windows: deduped,
            });
        }
    }

    let mut audits = Vec::new();
    if account_mode == AccountPriorityMode::Inherit
        && target_window_updated
        && let Some(target_sample) = next_state
            .checkpoint
            .as_ref()
            .and_then(|checkpoint| checkpoint.window(effective_rule.window))
            .cloned()
    {
        // 先处理跨代重置：清理上一周期的 ceiling 锁，并按规则锁存 quota_reset
        if target_window_rolled_over {
            if next_state.auto_hold == Some(PriorityAutoHold::QuotaCeiling) {
                next_state.auto_hold = None;
                next_state.auto_hold_reset_at = None;
                next_state.auto_hold_at = None;
            }
            if effective_rule.stop_on_reset {
                next_state.auto_hold = Some(PriorityAutoHold::QuotaReset);
                next_state.auto_hold_reset_at = Some(target_sample.reset_at);
                next_state.auto_hold_at = Some(observation.observed_at);
                audits.push(PriorityAuditTrigger::QuotaReset);
            }
        }
        // 再检查提前止损上限：命中后在当前周期内保持锁存，不与 auto_enable 抖动
        if let Some(limit) = effective_rule.stop_at_used_percent
            && target_sample.used_percent >= f64::from(limit)
        {
            let already_latched = next_state.auto_hold == Some(PriorityAutoHold::QuotaCeiling)
                && next_state.auto_hold_reset_at == Some(target_sample.reset_at);
            if !already_latched {
                next_state.auto_hold = Some(PriorityAutoHold::QuotaCeiling);
                next_state.auto_hold_reset_at = Some(target_sample.reset_at);
                next_state.auto_hold_at = Some(observation.observed_at);
                audits.push(PriorityAuditTrigger::QuotaCeiling);
            }
        }
    }

    PriorityObservationOutcome::Update(PriorityObservationTransition {
        reason: stored_reason(account_mode, effective_rule, &next_state),
        next_state,
        audits,
    })
}

fn stored_reason(
    account_mode: AccountPriorityMode,
    effective_rule: &PriorityAutoRule,
    state: &PriorityRuntimeState,
) -> String {
    if account_mode != AccountPriorityMode::Inherit {
        return "manual".to_owned();
    }
    if let Some(hold) = state.auto_hold {
        return hold.as_str().to_owned();
    }
    if !effective_rule.is_active() {
        return "off".to_owned();
    }
    if state
        .checkpoint
        .as_ref()
        .and_then(|checkpoint| checkpoint.window(effective_rule.window))
        .is_some()
    {
        "armed".to_owned()
    } else {
        "awaiting_baseline".to_owned()
    }
}

fn is_valid_percent(value: f64) -> bool {
    value.is_finite() && (0.0..=100.0).contains(&value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityCheckpointSummary {
    pub window: PriorityAutoWindow,
    pub observed_at: DateTime<Utc>,
    pub reset_at: DateTime<Utc>,
    pub used_percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityPolicyStatus {
    pub armed: bool,
    pub auto_active: bool,
    pub auto_hold: Option<PriorityAutoHold>,
    pub auto_hold_reset_at: Option<DateTime<Utc>>,
    pub auto_hold_at: Option<DateTime<Utc>>,
    pub last_observed_at: Option<DateTime<Utc>>,
    pub checkpoint: Option<PriorityCheckpointSummary>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPriorityPolicy {
    pub account_id: String,
    pub revision: u64,
    pub mode: AccountPriorityMode,
    /// `None` 表示继承全局规则，`Some` 表示账号独立覆写
    pub auto_rule: Option<PriorityAutoRule>,
    pub effective_auto_rule: PriorityAutoRule,
    pub effective_mode: FastMode,
    pub global: GlobalPriorityPolicy,
    pub status: PriorityPolicyStatus,
}

/// 账号列表行内嵌的精简快速模式摘要，避免前端按行拉取
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPrioritySummary {
    pub mode: AccountPriorityMode,
    pub effective_mode: FastMode,
    pub auto_hold: Option<PriorityAutoHold>,
    pub auto_active: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClearAutoHoldsResult {
    pub cleared_count: u64,
}

fn compute_status_reason(
    now: DateTime<Utc>,
    global: &GlobalPriorityPolicy,
    account_mode: AccountPriorityMode,
    effective_rule: &PriorityAutoRule,
    runtime_state: &PriorityRuntimeState,
    resolution: PriorityResolution,
) -> (bool, String, Option<PriorityCheckpointSummary>) {
    let target = runtime_state
        .checkpoint
        .as_ref()
        .and_then(|checkpoint| checkpoint.window(effective_rule.window));
    let checkpoint_summary = target.map(|sample| PriorityCheckpointSummary {
        window: sample.window,
        observed_at: sample.observed_at,
        reset_at: sample.reset_at,
        used_percent: sample.used_percent,
    });
    let has_valid_target = target.is_some_and(|sample| sample.reset_at > now);
    let armed = account_mode == AccountPriorityMode::Inherit
        && global.mode != FastMode::Disabled
        && effective_rule.is_active()
        && has_valid_target;
    let reason = if account_mode != AccountPriorityMode::Inherit {
        "manual"
    } else if global.mode == FastMode::Disabled {
        "global_disabled"
    } else if resolution.auto_active {
        "auto_enabled"
    } else if let Some(hold) = resolution.hold_active {
        hold.as_str()
    } else if !effective_rule.is_active() {
        "off"
    } else if has_valid_target {
        "armed"
    } else {
        "awaiting_baseline"
    };
    (armed, reason.to_owned(), checkpoint_summary)
}

/// 从已加载的全局策略与账号行构造完整账号策略视图
#[must_use]
pub fn build_account_priority_policy(
    now: DateTime<Utc>,
    account_id: impl Into<String>,
    revision: u64,
    global: GlobalPriorityPolicy,
    mode: AccountPriorityMode,
    auto_rule: Option<PriorityAutoRule>,
    runtime_state: &PriorityRuntimeState,
) -> AccountPriorityPolicy {
    let effective_auto_rule = auto_rule
        .clone()
        .unwrap_or_else(|| global.auto_rule.clone());
    let resolution = resolve_priority_decision(
        now,
        FastMode::Default,
        &global,
        mode,
        &effective_auto_rule,
        runtime_state,
    );
    let (armed, reason, checkpoint) = compute_status_reason(
        now,
        &global,
        mode,
        &effective_auto_rule,
        runtime_state,
        resolution,
    );
    // 详情页无条件暴露所有已持久化的可清除暂停锁（包含富余自动开启期间），与全局计数和一键解除严格一致
    let stored_hold = runtime_state.auto_hold;
    let show_hold = stored_hold.is_some();
    AccountPriorityPolicy {
        account_id: account_id.into(),
        revision,
        mode,
        auto_rule,
        effective_auto_rule,
        effective_mode: resolution.effective_mode,
        global,
        status: PriorityPolicyStatus {
            armed,
            auto_active: resolution.auto_active,
            auto_hold: stored_hold,
            auto_hold_reset_at: show_hold
                .then_some(runtime_state.auto_hold_reset_at)
                .flatten(),
            auto_hold_at: show_hold.then_some(runtime_state.auto_hold_at).flatten(),
            last_observed_at: runtime_state
                .checkpoint
                .as_ref()
                .map(|value| value.observed_at),
            checkpoint,
            reason,
        },
    }
}

/// 从列表查询行构造精简摘要，与详情页及请求路径共享同一解析函数
#[must_use]
pub fn summarize_account_priority(
    now: DateTime<Utc>,
    global: &GlobalPriorityPolicy,
    mode: AccountPriorityMode,
    auto_rule: Option<&PriorityAutoRule>,
    runtime_state: &PriorityRuntimeState,
) -> AccountPrioritySummary {
    let effective_rule = auto_rule.unwrap_or(&global.auto_rule);
    let resolution = resolve_priority_decision(
        now,
        FastMode::Default,
        global,
        mode,
        effective_rule,
        runtime_state,
    );
    let (_, reason, _) =
        compute_status_reason(now, global, mode, effective_rule, runtime_state, resolution);
    AccountPrioritySummary {
        mode,
        effective_mode: resolution.effective_mode,
        auto_hold: resolution.hold_active,
        auto_active: resolution.auto_active,
        reason,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PriorityPolicyError {
    #[error("priority policy parameters are invalid")]
    Invalid,
    #[error("priority policy revision changed")]
    Conflict,
    #[error("OpenAI OAuth account not found")]
    NotFound,
    #[error("priority policy store unavailable")]
    Unavailable,
}

#[async_trait]
pub trait PriorityPolicyStore: Send + Sync {
    async fn global(&self) -> Result<GlobalPriorityPolicy, PriorityPolicyError>;
    async fn update_global(
        &self,
        expected: u64,
        mode: FastMode,
        auto_rule: PriorityAutoRule,
        actor: &str,
    ) -> Result<GlobalPriorityPolicy, PriorityPolicyError>;
    async fn clear_auto_holds(
        &self,
        actor: &str,
    ) -> Result<ClearAutoHoldsResult, PriorityPolicyError>;
    async fn account(&self, id: &str) -> Result<AccountPriorityPolicy, PriorityPolicyError>;
    async fn update_account(
        &self,
        id: &str,
        expected: u64,
        mode: AccountPriorityMode,
        auto_rule: Option<PriorityAutoRule>,
        actor: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError>;
    async fn clear_account_auto_hold(
        &self,
        id: &str,
        actor: &str,
    ) -> Result<AccountPriorityPolicy, PriorityPolicyError>;
    /// 一次读取所选账号配置；group 为请求已冻结的禁止上限
    async fn resolve(&self, id: &str, group: FastMode) -> Result<FastMode, PriorityPolicyError>;
    /// Store 在账号/配置行锁内验证当前凭据版本与观测时间并提交系统审计
    async fn observe(
        &self,
        id: &str,
        observation: PriorityQuotaObservation,
    ) -> Result<(), PriorityPolicyError>;
}
