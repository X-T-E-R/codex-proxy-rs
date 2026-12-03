-- 放宽账号分组快速模式约束以支持超快速档位
alter table account_groups
  drop constraint account_groups_fast_mode_check,
  add constraint account_groups_fast_mode_check check (fast_mode in ('default', 'enabled', 'disabled', 'ultrafast'));
