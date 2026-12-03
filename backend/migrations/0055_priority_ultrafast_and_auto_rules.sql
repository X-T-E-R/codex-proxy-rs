-- 扩展全局与账号快速模式以支持 Ultrafast 档位与双向自动调度规则
alter table codex_priority_global
    drop constraint if exists codex_priority_global_mode_check,
    add constraint codex_priority_global_mode_check
        check (mode in ('default', 'enabled', 'ultrafast', 'disabled')),
    add column auto_rule jsonb not null
        default '{"window":"weekly","stopOnReset":false}'::jsonb;

alter table codex_priority_accounts
    drop constraint if exists codex_priority_accounts_mode_check,
    add constraint codex_priority_accounts_mode_check
        check (mode in ('inherit', 'default', 'enabled', 'ultrafast', 'disabled')),
    add column auto_rule jsonb,
    add column auto_hold text
        check (auto_hold in ('quota_reset', 'quota_ceiling')),
    add column auto_hold_reset_at timestamptz,
    add column auto_hold_at timestamptz,
    add column checkpoint jsonb;

-- 将已有全局配额重置关闭开关迁移至结构化自动规则
update codex_priority_global
   set auto_rule = jsonb_build_object(
           'window', 'weekly',
           'stopOnReset', auto_off_on_quota_reset
       );

-- 保留账号显式覆写（true 与 false 均不折叠为 NULL），NULL 继续表示继承全局
update codex_priority_accounts
   set auto_rule = jsonb_build_object(
           'window', 'weekly',
           'stopOnReset', auto_off_on_quota_reset
       )
 where auto_off_on_quota_reset is not null;

-- 将系统因配额重置自动禁用的账号转为继承模式 + quota_reset 自动暂停，手工禁用保持不变
update codex_priority_accounts
   set mode = 'inherit',
       auto_hold = 'quota_reset',
       auto_hold_at = last_auto_off_at
 where mode = 'disabled'
   and reason = 'quota_reset';
