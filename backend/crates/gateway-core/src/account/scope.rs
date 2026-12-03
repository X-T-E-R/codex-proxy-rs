//! 请求认证时冻结的账号范围与目录，不依赖路由选择器

use super::{AccountFeatureOptOuts, AccountOptionalFeature, FastMode, ProviderAccountId};
use crate::identity::ProviderKind;
use crate::validation::{IdentifierError, RoutingError};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

/// `account_groups.id` 的核心值对象
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountGroupId(String);

impl AccountGroupId {
    /// 校验并创建账号分组 ID
    pub fn new(value: impl Into<String>) -> Result<Self, IdentifierError> {
        let value = value.into();
        let Some(suffix) = value.strip_prefix("grp_") else {
            return Err(IdentifierError::MissingPrefix { expected: "grp_" });
        };
        if suffix.len() != 32
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(IdentifierError::InvalidFormat);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AccountGroupId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// 快照中一个账号的 Provider 与分组归属
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAccount {
    provider_kind: ProviderKind,
    group_ids: Arc<BTreeSet<AccountGroupId>>,
    model_access: super::AccountModelAccess,
    feature_opt_outs: AccountFeatureOptOuts,
}

impl RuntimeAccount {
    #[must_use]
    pub fn new(provider_kind: ProviderKind, group_ids: BTreeSet<AccountGroupId>) -> Self {
        Self {
            provider_kind,
            group_ids: Arc::new(group_ids),
            model_access: super::AccountModelAccess::all(),
            feature_opt_outs: AccountFeatureOptOuts::empty(),
        }
    }

    #[must_use]
    pub fn with_model_access(mut self, model_access: super::AccountModelAccess) -> Self {
        self.model_access = model_access;
        self
    }

    #[must_use]
    pub fn with_feature_opt_outs(mut self, feature_opt_outs: AccountFeatureOptOuts) -> Self {
        self.feature_opt_outs = feature_opt_outs;
        self
    }

    #[must_use]
    pub const fn feature_opt_outs(&self) -> &AccountFeatureOptOuts {
        &self.feature_opt_outs
    }

    #[must_use]
    pub const fn model_access(&self) -> &super::AccountModelAccess {
        &self.model_access
    }

    #[must_use]
    pub const fn provider_kind(&self) -> &ProviderKind {
        &self.provider_kind
    }

    #[must_use]
    pub fn group_ids(&self) -> &BTreeSet<AccountGroupId> {
        &self.group_ids
    }
}

/// 全快照共享的账号、Provider 与分组反向索引
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuntimeAccountDirectory {
    accounts: BTreeMap<ProviderAccountId, RuntimeAccount>,
    providers_with_accounts: BTreeSet<ProviderKind>,
    providers_by_group: BTreeMap<AccountGroupId, BTreeSet<ProviderKind>>,
    group_fast_modes: BTreeMap<AccountGroupId, FastMode>,
}

impl RuntimeAccountDirectory {
    #[must_use]
    pub fn new(accounts: BTreeMap<ProviderAccountId, RuntimeAccount>) -> Self {
        let mut providers_with_accounts = BTreeSet::new();
        let mut providers_by_group = BTreeMap::<AccountGroupId, BTreeSet<ProviderKind>>::new();
        for account in accounts.values() {
            providers_with_accounts.insert(account.provider_kind.clone());
            for group_id in account.group_ids.iter() {
                providers_by_group
                    .entry(group_id.clone())
                    .or_default()
                    .insert(account.provider_kind.clone());
            }
        }
        Self {
            accounts,
            providers_with_accounts,
            providers_by_group,
            group_fast_modes: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn with_group_fast_modes(mut self, policies: BTreeMap<AccountGroupId, FastMode>) -> Self {
        self.group_fast_modes = policies;
        self
    }

    #[must_use]
    pub fn account(&self, account_id: &ProviderAccountId) -> Option<&RuntimeAccount> {
        self.accounts.get(account_id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ProviderAccountId, &RuntimeAccount)> {
        self.accounts.iter()
    }

    #[must_use]
    pub fn providers_with_accounts(&self) -> &BTreeSet<ProviderKind> {
        &self.providers_with_accounts
    }

    #[must_use]
    pub fn providers_for_groups<'a>(
        &self,
        group_ids: impl IntoIterator<Item = &'a AccountGroupId>,
    ) -> BTreeSet<ProviderKind> {
        group_ids
            .into_iter()
            .filter_map(|group_id| self.providers_by_group.get(group_id))
            .flatten()
            .cloned()
            .collect()
    }
}

/// 历史请求保存的账号范围种类
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountRoutingScopeKind {
    All,
    Groups,
}

impl AccountRoutingScopeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Groups => "groups",
        }
    }
}

/// 请求开始时冻结的分组 ID 与名称
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingGroupSnapshot {
    id: AccountGroupId,
    name: String,
}

impl RoutingGroupSnapshot {
    #[must_use]
    pub fn new(id: AccountGroupId, name: String) -> Self {
        Self { id, name }
    }

    #[must_use]
    pub const fn id(&self) -> &AccountGroupId {
        &self.id
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// 请求历史所需的完整、稳定账号范围快照
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRoutingSnapshot {
    kind: AccountRoutingScopeKind,
    groups: Arc<[RoutingGroupSnapshot]>,
}

impl AccountRoutingSnapshot {
    #[must_use]
    pub fn all() -> Self {
        Self {
            kind: AccountRoutingScopeKind::All,
            groups: Arc::from([]),
        }
    }

    #[must_use]
    pub fn groups(groups: Vec<RoutingGroupSnapshot>) -> Self {
        Self {
            kind: AccountRoutingScopeKind::Groups,
            groups: Arc::from(groups),
        }
    }

    #[must_use]
    pub const fn kind(&self) -> AccountRoutingScopeKind {
        self.kind
    }

    #[must_use]
    pub fn groups_snapshot(&self) -> &[RoutingGroupSnapshot] {
        &self.groups
    }
}

/// Key 持久 binding 编译出的账号权限
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientRoutingScope {
    AllAccounts,
    Restricted {
        bound_groups: Arc<[RoutingGroupSnapshot]>,
        enabled_group_ids: Arc<BTreeSet<AccountGroupId>>,
        provider_kinds: Arc<BTreeSet<ProviderKind>>,
    },
}

impl ClientRoutingScope {
    #[must_use]
    pub fn all_accounts() -> Self {
        Self::AllAccounts
    }

    pub fn restricted(
        bound_groups: Vec<RoutingGroupSnapshot>,
        enabled_group_ids: BTreeSet<AccountGroupId>,
        provider_kinds: BTreeSet<ProviderKind>,
    ) -> Result<Self, RoutingError> {
        if bound_groups.is_empty() {
            return Err(RoutingError::InvalidAccountScope);
        }
        Ok(Self::Restricted {
            bound_groups: Arc::from(bound_groups),
            enabled_group_ids: Arc::new(enabled_group_ids),
            provider_kinds: Arc::new(provider_kinds),
        })
    }
}

/// 一次认证随 RuntimeSnapshot 冻结的账号目录与 Key 权限
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenAccountScope {
    allow_image_generation: bool,
    fast_mode_override: Option<FastMode>,
    request_profiles: BTreeMap<ProviderKind, super::OpaqueProviderData>,
    directory: Arc<RuntimeAccountDirectory>,
    client_scope: ClientRoutingScope,
    provider_kinds: Arc<BTreeSet<ProviderKind>>,
    allowed_account_ids: Option<Arc<BTreeSet<ProviderAccountId>>>,
    excluded_account_ids: Arc<BTreeSet<ProviderAccountId>>,
}

impl FrozenAccountScope {
    /// Key 绑定分组合并后的生图权限，与账号成员资格一同冻结
    #[must_use]
    pub const fn with_image_generation(mut self, allowed: bool) -> Self {
        self.allow_image_generation = allowed;
        self
    }

    #[must_use]
    pub const fn allows_image_generation(&self) -> bool {
        self.allow_image_generation
    }

    /// 与 Key 授权范围一同冻结；具体字段只由对应 Provider 解释
    #[must_use]
    pub fn with_request_profiles(
        mut self,
        profiles: BTreeMap<ProviderKind, super::OpaqueProviderData>,
    ) -> Self {
        self.request_profiles = profiles;
        self
    }

    #[must_use]
    pub fn request_profile(&self, provider: &ProviderKind) -> Option<&super::OpaqueProviderData> {
        self.request_profiles.get(provider)
    }

    #[must_use]
    pub fn request_profiles(&self) -> &BTreeMap<ProviderKind, super::OpaqueProviderData> {
        &self.request_profiles
    }

    /// 显式请求覆盖独立于分组策略；None 表示按选中账号的有效分组计算
    #[must_use]
    pub const fn with_fast_mode_override(mut self, fast_mode: Option<FastMode>) -> Self {
        self.fast_mode_override = fast_mode;
        self
    }

    #[must_use]
    pub const fn fast_mode_override(&self) -> Option<FastMode> {
        self.fast_mode_override
    }

    /// 只合并当前 Key 授权该账号与模型的启用分组，换号仍使用同一冻结目录
    #[must_use]
    pub fn fast_mode_for_account(
        &self,
        account_id: &ProviderAccountId,
        upstream_model: &str,
    ) -> FastMode {
        if let Some(mode) = self.fast_mode_override {
            return mode;
        }
        let Some(account) = self.directory.account(account_id) else {
            return FastMode::Default;
        };
        if !account.model_access.allows(upstream_model) {
            return FastMode::Default;
        }
        let ClientRoutingScope::Restricted {
            enabled_group_ids, ..
        } = &self.client_scope
        else {
            return FastMode::Default;
        };
        account
            .group_ids()
            .iter()
            .filter(|id| enabled_group_ids.contains(*id))
            .filter_map(|id| self.directory.group_fast_modes.get(id))
            .fold(FastMode::Default, |mode, other| mode.merge(*other))
    }

    #[must_use]
    pub fn new(directory: Arc<RuntimeAccountDirectory>, client_scope: ClientRoutingScope) -> Self {
        let provider_kinds = match &client_scope {
            ClientRoutingScope::AllAccounts => Arc::new(directory.providers_with_accounts.clone()),
            ClientRoutingScope::Restricted { provider_kinds, .. } => Arc::clone(provider_kinds),
        };
        Self {
            allow_image_generation: true,
            fast_mode_override: None,
            request_profiles: BTreeMap::new(),
            directory,
            client_scope,
            provider_kinds,
            allowed_account_ids: None,
            excluded_account_ids: Arc::default(),
        }
    }

    /// 在已经冻结的 Key 范围内施加一次请求局部的 Provider/账号交集
    ///
    /// 空集合表示该维度不额外收窄；非空集合即使没有有效交集也保持为空，
    /// 不能回退为父请求的完整范围
    #[must_use]
    pub fn restricted_to(
        &self,
        providers: &BTreeSet<ProviderKind>,
        accounts: &BTreeSet<ProviderAccountId>,
    ) -> Self {
        let mut restricted = self.clone();
        let mut provider_kinds = self.provider_kinds.as_ref().clone();
        if !providers.is_empty() {
            provider_kinds.retain(|provider| providers.contains(provider));
        }
        if !accounts.is_empty() {
            let allowed_account_ids = accounts
                .iter()
                .filter(|account| self.allows(account))
                .cloned()
                .collect::<BTreeSet<_>>();
            provider_kinds.retain(|provider| {
                allowed_account_ids.iter().any(|account| {
                    self.directory
                        .account(account)
                        .is_some_and(|entry| entry.provider_kind() == provider)
                })
            });
            restricted.allowed_account_ids = Some(Arc::new(allowed_account_ids));
        }
        restricted.provider_kinds = Arc::new(provider_kinds);
        restricted
    }

    /// 排除父 attempt 当前已经持有的账号，避免嵌套调用形成账号 lease 自等待
    #[must_use]
    pub fn excluding_account(&self, account: ProviderAccountId) -> Self {
        let mut restricted = self.clone();
        let mut excluded = self.excluded_account_ids.as_ref().clone();
        excluded.insert(account);
        restricted.excluded_account_ids = Arc::new(excluded);
        restricted
    }

    #[must_use]
    pub fn allows(&self, account_id: &ProviderAccountId) -> bool {
        let Some(account) = self.directory.account(account_id) else {
            return false;
        };
        if self.excluded_account_ids.contains(account_id)
            || !self.provider_kinds.contains(account.provider_kind())
            || self
                .allowed_account_ids
                .as_ref()
                .is_some_and(|accounts| !accounts.contains(account_id))
        {
            return false;
        }
        match &self.client_scope {
            ClientRoutingScope::AllAccounts => true,
            ClientRoutingScope::Restricted {
                enabled_group_ids, ..
            } => account
                .group_ids()
                .iter()
                .any(|group_id| enabled_group_ids.contains(group_id)),
        }
    }

    #[must_use]
    pub fn allows_model(&self, account_id: &ProviderAccountId, upstream_model: &str) -> bool {
        self.allows(account_id)
            && self
                .directory
                .account(account_id)
                .is_some_and(|account| account.model_access.allows(upstream_model))
    }

    /// 目录按整个授权账号池过滤，不能只看用于获取元数据的账号政策
    #[must_use]
    pub fn allows_provider_model(&self, provider: &ProviderKind, upstream_model: &str) -> bool {
        self.provider_kinds.contains(provider)
            && self.directory.accounts.iter().any(|(id, account)| {
                account.provider_kind() == provider && self.allows_model(id, upstream_model)
            })
    }

    #[must_use]
    pub fn provider_kinds(&self) -> &BTreeSet<ProviderKind> {
        &self.provider_kinds
    }

    /// 返回冻结目录中账号所属 Provider；调用方仍须另行检查 [`Self::allows`]
    #[must_use]
    pub fn account_provider(&self, account_id: &ProviderAccountId) -> Option<&ProviderKind> {
        self.directory
            .account(account_id)
            .map(RuntimeAccount::provider_kind)
    }

    #[must_use]
    pub fn routing_snapshot(&self) -> AccountRoutingSnapshot {
        match &self.client_scope {
            ClientRoutingScope::AllAccounts => AccountRoutingSnapshot::all(),
            ClientRoutingScope::Restricted { bound_groups, .. } => {
                AccountRoutingSnapshot::groups(bound_groups.to_vec())
            }
        }
    }

    #[must_use]
    pub const fn directory(&self) -> &Arc<RuntimeAccountDirectory> {
        &self.directory
    }

    /// 当前授权范围内是否有账号显式关闭该功能
    #[must_use]
    pub fn any_opted_out(&self, feature: AccountOptionalFeature) -> bool {
        self.directory
            .iter()
            .any(|(id, account)| self.allows(id) && account.feature_opt_outs().contains(feature))
    }

    /// 该账号是否在冻结目录里显式关闭该功能；目录中没有的账号按未关闭处理
    #[must_use]
    pub fn opts_out(
        &self,
        account_id: &ProviderAccountId,
        feature: AccountOptionalFeature,
    ) -> bool {
        self.directory
            .account(account_id)
            .is_some_and(|account| account.feature_opt_outs().contains(feature))
    }

    /// 把仍继承该功能的范围内账号排除出本次选择，已显式关闭的账号保持可选
    #[must_use]
    pub fn excluding_accounts_inheriting(&self, feature: AccountOptionalFeature) -> Self {
        let mut excluded = self.excluded_account_ids.as_ref().clone();
        for (id, account) in self.directory.iter() {
            if self.allows(id) && !account.feature_opt_outs().contains(feature) {
                excluded.insert(id.clone());
            }
        }
        let mut restricted = self.clone();
        restricted.excluded_account_ids = Arc::new(excluded);
        restricted
    }
}
