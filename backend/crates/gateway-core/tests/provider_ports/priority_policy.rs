//! 快速模式覆盖优先级、双向自动规则校验、纯解析矩阵与配额代次观测合同

use chrono::{Duration, TimeZone as _, Utc};
use gateway_core::{account::FastMode, provider_ports::priority_policy::*};

fn ts(seconds: i64) -> chrono::DateTime<Utc> {
    Utc.timestamp_opt(seconds, 0).unwrap()
}

fn global_policy(mode: FastMode, auto_rule: PriorityAutoRule) -> GlobalPriorityPolicy {
    GlobalPriorityPolicy {
        revision: 1,
        mode,
        auto_rule,
        active_auto_hold_count: 0,
    }
}

fn weekly_window(reset_at: i64, used_percent: f64) -> PriorityWindowObservation {
    PriorityWindowObservation {
        window: PriorityAutoWindow::Weekly,
        key: "codex:604800".to_owned(),
        reset_at: ts(reset_at),
        used_percent,
    }
}

fn short_window(reset_at: i64, used_percent: f64) -> PriorityWindowObservation {
    PriorityWindowObservation {
        window: PriorityAutoWindow::Primary5h,
        key: "codex:18000".to_owned(),
        reset_at: ts(reset_at),
        used_percent,
    }
}

fn checkpoint(
    owner_key: &str,
    observed_at: i64,
    windows: Vec<PriorityWindowCheckpoint>,
) -> PriorityAccountCheckpoint {
    PriorityAccountCheckpoint {
        owner_key: owner_key.to_owned(),
        observed_at: ts(observed_at),
        windows,
    }
}

fn weekly_cp(observed_at: i64, reset_at: i64, used_percent: f64) -> PriorityWindowCheckpoint {
    PriorityWindowCheckpoint {
        window: PriorityAutoWindow::Weekly,
        key: "codex:604800".to_owned(),
        observed_at: ts(observed_at),
        reset_at: ts(reset_at),
        used_percent,
    }
}

fn short_cp(observed_at: i64, reset_at: i64, used_percent: f64) -> PriorityWindowCheckpoint {
    PriorityWindowCheckpoint {
        window: PriorityAutoWindow::Primary5h,
        key: "codex:18000".to_owned(),
        observed_at: ts(observed_at),
        reset_at: ts(reset_at),
        used_percent,
    }
}

#[test]
fn rule_validation_enforces_window_lead_hours_thresholds_and_anti_flapping_bounds() {
    // 合法周窗口双向规则
    let valid_weekly = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: true,
        stop_at_used_percent: Some(85),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Ultrafast,
            lead_hours: 167,
            max_used_percent: 85,
        }),
    };
    assert_eq!(valid_weekly.validate(), Ok(()));

    // 合法 5h 窗口边界
    let valid_5h = PriorityAutoRule {
        window: PriorityAutoWindow::Primary5h,
        stop_on_reset: false,
        stop_at_used_percent: Some(90),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Enabled,
            lead_hours: 4,
            max_used_percent: 60,
        }),
    };
    assert_eq!(valid_5h.validate(), Ok(()));

    // 非法组合逐项拒绝
    let invalid_cases = [
        // Weekly lead_hours 越界
        PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Enabled,
                lead_hours: 0,
                max_used_percent: 50,
            }),
            ..Default::default()
        },
        PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Enabled,
                lead_hours: 168,
                max_used_percent: 50,
            }),
            ..Default::default()
        },
        // 5h lead_hours 越界
        PriorityAutoRule {
            window: PriorityAutoWindow::Primary5h,
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Enabled,
                lead_hours: 5,
                max_used_percent: 50,
            }),
            ..Default::default()
        },
        // 目标档位只允许 Enabled / Ultrafast
        PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Default,
                lead_hours: 24,
                max_used_percent: 50,
            }),
            ..Default::default()
        },
        PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Disabled,
                lead_hours: 24,
                max_used_percent: 50,
            }),
            ..Default::default()
        },
        // 百分比越界
        PriorityAutoRule {
            stop_at_used_percent: Some(0),
            ..Default::default()
        },
        PriorityAutoRule {
            stop_at_used_percent: Some(101),
            ..Default::default()
        },
        PriorityAutoRule {
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Enabled,
                lead_hours: 12,
                max_used_percent: 0,
            }),
            ..Default::default()
        },
        PriorityAutoRule {
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Enabled,
                lead_hours: 12,
                max_used_percent: 101,
            }),
            ..Default::default()
        },
        // 跨字段防抖：auto_enable.max_used_percent 不可高于 stop_at_used_percent
        PriorityAutoRule {
            window: PriorityAutoWindow::Weekly,
            stop_at_used_percent: Some(70),
            auto_enable: Some(PriorityAutoEnableRule {
                target_mode: FastMode::Ultrafast,
                lead_hours: 24,
                max_used_percent: 71,
            }),
            ..Default::default()
        },
    ];
    for rule in invalid_cases {
        assert_eq!(
            rule.validate(),
            Err(PriorityPolicyError::Invalid),
            "{rule:?}"
        );
    }
}

#[test]
fn deterministic_resolution_covers_group_veto_manual_modes_global_disabled_holds_and_late_window() {
    let now = ts(1_000_000);
    let reset_in_12h = 1_000_000 + 12 * 3600;
    let reset_in_48h = 1_000_000 + 48 * 3600;
    let auto_rule = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: true,
        stop_at_used_percent: Some(80),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Ultrafast,
            lead_hours: 24,
            max_used_percent: 60,
        }),
    };
    let surplus_state = PriorityRuntimeState {
        auto_hold: None,
        auto_hold_reset_at: None,
        auto_hold_at: None,
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_900,
            vec![weekly_cp(999_900, reset_in_12h, 40.0)],
        )),
    };
    let global_default = global_policy(FastMode::Default, auto_rule.clone());
    let global_enabled = global_policy(FastMode::Enabled, auto_rule.clone());
    let global_disabled = global_policy(FastMode::Disabled, auto_rule.clone());

    // 1. 分组 Disabled 硬否决，即使账号手工 Ultrafast 或自动开启满足
    for mode in [
        AccountPriorityMode::Inherit,
        AccountPriorityMode::Default,
        AccountPriorityMode::Enabled,
        AccountPriorityMode::Ultrafast,
        AccountPriorityMode::Disabled,
    ] {
        assert_eq!(
            resolve_effective_mode(
                now,
                FastMode::Disabled,
                &global_enabled,
                mode,
                &auto_rule,
                &surplus_state,
            ),
            FastMode::Disabled
        );
    }

    // 2. 手工四档永远返回自身，不受全局禁用、auto_hold 或 auto_enable 干扰
    let held_state = PriorityRuntimeState {
        auto_hold: Some(PriorityAutoHold::QuotaCeiling),
        auto_hold_reset_at: Some(ts(reset_in_12h)),
        auto_hold_at: Some(ts(999_900)),
        checkpoint: surplus_state.checkpoint.clone(),
    };
    for (account_mode, expected) in [
        (AccountPriorityMode::Default, FastMode::Default),
        (AccountPriorityMode::Enabled, FastMode::Enabled),
        (AccountPriorityMode::Ultrafast, FastMode::Ultrafast),
        (AccountPriorityMode::Disabled, FastMode::Disabled),
    ] {
        assert_eq!(
            resolve_effective_mode(
                now,
                FastMode::Enabled,
                &global_disabled,
                account_mode,
                &auto_rule,
                &held_state,
            ),
            expected
        );
    }

    // 3. Inherit + 全局 Disabled 不能被继承的 auto_enable 覆盖
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Ultrafast,
            &global_disabled,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &surplus_state,
        ),
        FastMode::Disabled
    );

    // 4. Inherit + QuotaCeiling 在同一周期内即使已落入临近窗口也保持 Disabled
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Default,
            &global_enabled,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &held_state,
        ),
        FastMode::Disabled
    );

    // 5. QuotaCeiling 只能由 evaluate_observation 的 confirmed_rollover 或管理员清除释放，
    // 读路径绝不凭 checkpoint 猜测自动失效，且详情视图始终原样暴露持久化暂停锁
    let drifted_without_rollover = PriorityRuntimeState {
        auto_hold: Some(PriorityAutoHold::QuotaCeiling),
        auto_hold_reset_at: Some(ts(reset_in_12h)),
        auto_hold_at: Some(ts(999_800)),
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            reset_in_12h + 1,
            vec![weekly_cp(reset_in_12h + 1, reset_in_12h + 10, 40.0)],
        )),
    };
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Default,
            &global_enabled,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &drifted_without_rollover,
        ),
        FastMode::Disabled
    );
    let view = build_account_priority_policy(
        now,
        "acct_1",
        1,
        global_default.clone(),
        AccountPriorityMode::Inherit,
        None,
        &drifted_without_rollover,
    );
    assert_eq!(view.effective_mode, FastMode::Disabled);
    assert_eq!(view.status.auto_hold, Some(PriorityAutoHold::QuotaCeiling));

    // 6. Inherit + QuotaReset：重置刚发生（距离下次重置 48h > 24h）保持 Disabled，零抖动
    let post_reset_early = PriorityRuntimeState {
        auto_hold: Some(PriorityAutoHold::QuotaReset),
        auto_hold_reset_at: Some(ts(reset_in_48h)),
        auto_hold_at: Some(ts(999_900)),
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_900,
            vec![weekly_cp(999_900, reset_in_48h, 0.0)],
        )),
    };
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Default,
            &global_enabled,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &post_reset_early,
        ),
        FastMode::Disabled
    );

    // 7. Inherit + QuotaReset：进入本周期临近重置窗口且富余（< 60%）时自动恢复 Ultrafast
    let post_reset_late = PriorityRuntimeState {
        auto_hold: Some(PriorityAutoHold::QuotaReset),
        auto_hold_reset_at: Some(ts(reset_in_12h)),
        auto_hold_at: Some(ts(500_000)),
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_900,
            vec![weekly_cp(999_900, reset_in_12h, 59.9)],
        )),
    };
    let resumed = resolve_priority_decision(
        now,
        FastMode::Default,
        &global_default,
        AccountPriorityMode::Inherit,
        &auto_rule,
        &post_reset_late,
    );
    assert_eq!(resumed.effective_mode, FastMode::Ultrafast);
    assert!(resumed.auto_active);
    assert_eq!(resumed.hold_active, None);

    // 8. 严格小于边界：used_percent == max_used_percent (60.0) 不触发自动开启
    let at_boundary = PriorityRuntimeState {
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_900,
            vec![weekly_cp(999_900, reset_in_12h, 60.0)],
        )),
        ..Default::default()
    };
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Enabled,
            &global_default,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &at_boundary,
        ),
        FastMode::Enabled
    );

    // 9. 过期检查点（reset_at <= now）绝不触发自动开启
    let expired_cp = PriorityRuntimeState {
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_000,
            vec![weekly_cp(999_000, 999_500, 10.0)],
        )),
        ..Default::default()
    };
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Default,
            &global_default,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &expired_cp,
        ),
        FastMode::Default
    );

    // 10. 缺少周窗口检查点（仅有 5h 窗口）时绝不静默回退到 5h 触发周规则
    let only_5h = PriorityRuntimeState {
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            999_900,
            vec![short_cp(999_900, 1_000_000 + 3600, 10.0)],
        )),
        ..Default::default()
    };
    assert_eq!(
        resolve_effective_mode(
            now,
            FastMode::Default,
            &global_default,
            AccountPriorityMode::Inherit,
            &auto_rule,
            &only_5h,
        ),
        FastMode::Default
    );
}

#[test]
fn rollover_confirms_across_credential_revision_increments_and_blocks_owner_mismatch_or_rewind() {
    let rule = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: true,
        stop_at_used_percent: Some(85),
        auto_enable: None,
    };
    let initial = PriorityRuntimeState::default();

    // 首次建基线
    let baseline_obs = PriorityQuotaObservation {
        credential_revision: 1,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(1_000),
        windows: vec![weekly_window(2_000, 70.0), short_window(1_500, 20.0)],
    };
    let PriorityObservationOutcome::Update(step1) =
        evaluate_observation(AccountPriorityMode::Inherit, &rule, &initial, &baseline_obs)
    else {
        panic!("expected baseline update");
    };
    assert_eq!(step1.next_state.auto_hold, None);
    assert!(step1.audits.is_empty());

    // 到达上限 85%：锁存 QuotaCeiling 并记录一次 system:quota_ceiling
    let ceiling_obs = PriorityQuotaObservation {
        credential_revision: 2, // cookie / token 刷新导致 revision 递增
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(1_200),
        windows: vec![weekly_window(2_000, 85.0)],
    };
    let PriorityObservationOutcome::Update(step2) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step1.next_state,
        &ceiling_obs,
    ) else {
        panic!("expected ceiling update");
    };
    assert_eq!(
        step2.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaCeiling)
    );
    assert_eq!(step2.audits, vec![PriorityAuditTrigger::QuotaCeiling]);
    // 未出现在本次观测中的 5h 检查点被原样保留
    assert!(
        step2
            .next_state
            .checkpoint
            .as_ref()
            .unwrap()
            .window(PriorityAutoWindow::Primary5h)
            .is_some()
    );

    // 周期内再次超过 85% 不重复写审计
    let ceiling_again = PriorityQuotaObservation {
        credential_revision: 3,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(1_300),
        windows: vec![weekly_window(2_000, 92.0)],
    };
    let PriorityObservationOutcome::Update(step2b) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step2.next_state,
        &ceiling_again,
    ) else {
        panic!("expected checkpoint update");
    };
    assert_eq!(
        step2b.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaCeiling)
    );
    assert!(step2b.audits.is_empty());

    // 仅用量下降但未越过旧 reset_at（1_500 < 2_000）：不得误判重置
    let premature_drop = PriorityQuotaObservation {
        credential_revision: 4,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(1_500),
        windows: vec![weekly_window(8_000, 0.0)],
    };
    let PriorityObservationOutcome::Update(step_no_reset) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step1.next_state,
        &premature_drop,
    ) else {
        panic!("expected update");
    };
    assert_eq!(step_no_reset.next_state.auto_hold, None);
    assert!(step_no_reset.audits.is_empty());

    // 迟到的旧 reset_at 样本（1_900 < 2_000）：绝不回退检查点
    let stale_reset_obs = PriorityQuotaObservation {
        credential_revision: 5,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(1_600),
        windows: vec![weekly_window(1_900, 5.0)],
    };
    assert_eq!(
        evaluate_observation(
            AccountPriorityMode::Inherit,
            &rule,
            &step2b.next_state,
            &stale_reset_obs,
        ),
        PriorityObservationOutcome::Ignore
    );

    // 跨 credential_revision 递增的真实自然跨代重置：清理旧 QuotaCeiling 并锁存 QuotaReset
    let rollover_obs = PriorityQuotaObservation {
        credential_revision: 9,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(2_100),
        windows: vec![weekly_window(606_800, 3.0)],
    };
    let PriorityObservationOutcome::Update(step3) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step2b.next_state,
        &rollover_obs,
    ) else {
        panic!("expected rollover update");
    };
    assert_eq!(
        step3.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaReset)
    );
    assert_eq!(step3.next_state.auto_hold_reset_at, Some(ts(606_800)));
    assert_eq!(step3.audits, vec![PriorityAuditTrigger::QuotaReset]);

    // 仅有 5h 窗口跨代时，周窗口规则绝不误触发
    let only_5h_rollover = PriorityQuotaObservation {
        credential_revision: 10,
        owner_key: Some("acct_1:user_a:ws_1".to_owned()),
        observed_at: ts(2_200),
        windows: vec![short_window(20_000, 0.0)],
    };
    let PriorityObservationOutcome::Update(step_5h) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step1.next_state,
        &only_5h_rollover,
    ) else {
        panic!("expected 5h checkpoint update");
    };
    assert_eq!(step_5h.next_state.auto_hold, None);
    assert!(step_5h.audits.is_empty());
    assert_eq!(
        step_5h
            .next_state
            .checkpoint
            .as_ref()
            .unwrap()
            .window(PriorityAutoWindow::Weekly)
            .unwrap()
            .reset_at,
        ts(2_000)
    );

    // 上游身份变更：替换基线、清理旧身份 hold，绝不触发重置
    let different_owner = PriorityQuotaObservation {
        credential_revision: 11,
        owner_key: Some("acct_1:user_b:ws_2".to_owned()),
        observed_at: ts(3_000),
        windows: vec![weekly_window(700_000, 0.0)],
    };
    let PriorityObservationOutcome::Update(step_owner) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step3.next_state,
        &different_owner,
    ) else {
        panic!("expected baseline replacement");
    };
    assert_eq!(step_owner.next_state.auto_hold, None);
    assert!(step_owner.audits.is_empty());
    assert_eq!(
        step_owner.next_state.checkpoint.as_ref().unwrap().owner_key,
        "acct_1:user_b:ws_2"
    );

    // 缺失上游身份：清除旧检查点，绝不触发重置
    let missing_owner = PriorityQuotaObservation {
        credential_revision: 12,
        owner_key: None,
        observed_at: ts(4_000),
        windows: vec![weekly_window(800_000, 0.0)],
    };
    let PriorityObservationOutcome::Update(step_missing) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &step_owner.next_state,
        &missing_owner,
    ) else {
        panic!("expected checkpoint clear");
    };
    assert!(step_missing.next_state.checkpoint.is_none());
    assert!(step_missing.audits.is_empty());

    // 手工档位仍更新检查点但不锁存 auto_hold
    let PriorityObservationOutcome::Update(step_manual) = evaluate_observation(
        AccountPriorityMode::Ultrafast,
        &rule,
        &step1.next_state,
        &rollover_obs,
    ) else {
        panic!("expected manual checkpoint update");
    };
    assert_eq!(step_manual.next_state.auto_hold, None);
    assert!(step_manual.audits.is_empty());
    assert_eq!(
        step_manual
            .next_state
            .checkpoint
            .as_ref()
            .unwrap()
            .window(PriorityAutoWindow::Weekly)
            .unwrap()
            .reset_at,
        ts(606_800)
    );
}

#[test]
fn rollover_does_not_oscillate_at_zero_percent_and_resumes_in_next_cycle_late_window() {
    let rule = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: true,
        stop_at_used_percent: Some(80),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Ultrafast,
            lead_hours: 24,
            max_used_percent: 60,
        }),
    };
    let global = global_policy(FastMode::Default, rule.clone());
    let base_reset = 10_000_000;
    let next_reset = base_reset + 7 * 86_400;

    let before_reset = PriorityRuntimeState {
        checkpoint: Some(checkpoint(
            "acct:u1:w1",
            base_reset - 3600,
            vec![weekly_cp(base_reset - 3600, base_reset, 30.0)],
        )),
        ..Default::default()
    };
    // 距重置 1h 且仅用 30%：自动开启 Ultrafast
    assert_eq!(
        resolve_effective_mode(
            ts(base_reset - 3600),
            FastMode::Default,
            &global,
            AccountPriorityMode::Inherit,
            &rule,
            &before_reset,
        ),
        FastMode::Ultrafast
    );

    // 跨过重置点：用量归 0%，距离新重置 168h > 24h -> 锁存 QuotaReset 且保持 Disabled
    let rollover = PriorityQuotaObservation {
        credential_revision: 5,
        owner_key: Some("acct:u1:w1".to_owned()),
        observed_at: ts(base_reset + 60),
        windows: vec![weekly_window(next_reset, 0.0)],
    };
    let PriorityObservationOutcome::Update(after_reset) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &before_reset,
        &rollover,
    ) else {
        panic!("expected rollover");
    };
    assert_eq!(
        after_reset.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaReset)
    );
    assert_eq!(
        resolve_effective_mode(
            ts(base_reset + 60),
            FastMode::Default,
            &global,
            AccountPriorityMode::Inherit,
            &rule,
            &after_reset.next_state,
        ),
        FastMode::Disabled
    );

    // 下一周期进入临近重置 24h 内（剩余 12h）且已用 25% < 60% -> 平滑恢复 Ultrafast
    let next_late_time = ts(next_reset - 12 * 3600);
    let next_late_obs = PriorityQuotaObservation {
        credential_revision: 6,
        owner_key: Some("acct:u1:w1".to_owned()),
        observed_at: next_late_time,
        windows: vec![weekly_window(next_reset, 25.0)],
    };
    let PriorityObservationOutcome::Update(in_next_late) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &after_reset.next_state,
        &next_late_obs,
    ) else {
        panic!("expected observation update");
    };
    assert_eq!(
        resolve_effective_mode(
            next_late_time + Duration::seconds(5),
            FastMode::Default,
            &global,
            AccountPriorityMode::Inherit,
            &rule,
            &in_next_late.next_state,
        ),
        FastMode::Ultrafast
    );
}

#[test]
fn ceiling_hold_survives_pre_deadline_reset_drift_without_confirmed_rollover() {
    let rule = PriorityAutoRule {
        window: PriorityAutoWindow::Weekly,
        stop_on_reset: false,
        stop_at_used_percent: Some(80),
        auto_enable: Some(PriorityAutoEnableRule {
            target_mode: FastMode::Ultrafast,
            lead_hours: 24,
            max_used_percent: 60,
        }),
    };
    let global = global_policy(FastMode::Default, rule.clone());

    // 在 t=90 命中 85% 止损上限，原 reset_at=100
    let latched = PriorityRuntimeState {
        auto_hold: Some(PriorityAutoHold::QuotaCeiling),
        auto_hold_reset_at: Some(ts(100)),
        auto_hold_at: Some(ts(90)),
        checkpoint: Some(checkpoint("acct:u1:w1", 90, vec![weekly_cp(90, 100, 85.0)])),
    };

    // t=95（尚未跨过 100）：上游边界轻微顺延至 105
    let PriorityObservationOutcome::Update(after_drift) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &latched,
        &PriorityQuotaObservation {
            credential_revision: 1,
            owner_key: Some("acct:u1:w1".to_owned()),
            observed_at: ts(95),
            windows: vec![weekly_window(105, 85.0)],
        },
    ) else {
        panic!("expected checkpoint drift update");
    };
    assert_eq!(
        after_drift.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaCeiling)
    );

    // t=101（越过旧 100 但仍未越过当前边界 105），即使读到 30% 也不得在无确认跨代时释放上限锁
    let PriorityObservationOutcome::Update(at_101) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &after_drift.next_state,
        &PriorityQuotaObservation {
            credential_revision: 1,
            owner_key: Some("acct:u1:w1".to_owned()),
            observed_at: ts(101),
            windows: vec![weekly_window(105, 30.0)],
        },
    ) else {
        panic!("expected t=101 update");
    };
    assert_eq!(
        at_101.next_state.auto_hold,
        Some(PriorityAutoHold::QuotaCeiling)
    );
    let view = build_account_priority_policy(
        ts(102),
        "acct",
        1,
        global.clone(),
        AccountPriorityMode::Inherit,
        None,
        &at_101.next_state,
    );
    assert_eq!(view.effective_mode, FastMode::Disabled);
    assert_eq!(view.status.auto_hold, Some(PriorityAutoHold::QuotaCeiling));

    // t=106 越过当前边界 105 且新周期 reset_at 推进至 604_905：确认跨代并释放 QuotaCeiling
    let PriorityObservationOutcome::Update(rolled) = evaluate_observation(
        AccountPriorityMode::Inherit,
        &rule,
        &at_101.next_state,
        &PriorityQuotaObservation {
            credential_revision: 1,
            owner_key: Some("acct:u1:w1".to_owned()),
            observed_at: ts(106),
            windows: vec![weekly_window(604_905, 5.0)],
        },
    ) else {
        panic!("expected confirmed rollover update");
    };
    assert_eq!(rolled.next_state.auto_hold, None);
    assert_eq!(
        resolve_effective_mode(
            ts(106),
            FastMode::Enabled,
            &global,
            AccountPriorityMode::Inherit,
            &rule,
            &rolled.next_state,
        ),
        FastMode::Enabled
    );
}
