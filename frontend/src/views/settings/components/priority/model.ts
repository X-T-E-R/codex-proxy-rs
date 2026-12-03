import type { PriorityAutoEnableTarget, PriorityAutoRule, PriorityAutoWindow } from '@/api'

export interface PriorityAutoRuleForm {
  window: PriorityAutoWindow
  stopOnReset: boolean
  stopAtEnabled: boolean
  stopAtUsedPercent: string
  autoEnableEnabled: boolean
  autoEnableTargetMode: PriorityAutoEnableTarget
  autoEnableLeadHours: string
  autoEnableMaxUsedPercent: string
}

export type PriorityAutoRuleErrorKey
  = | 'lead_hours'
    | 'max_used_percent'
    | 'stop_at_used_percent'
    | 'threshold_order'

export function maxLeadHoursForWindow(window: PriorityAutoWindow): number {
  return window === 'weekly' ? 167 : 4
}

export function defaultLeadHoursForWindow(window: PriorityAutoWindow): number {
  return window === 'weekly' ? 24 : 2
}

export function explicitOffAutoRule(window: PriorityAutoWindow = 'weekly'): PriorityAutoRule {
  return {
    window,
    stopOnReset: false,
    stopAtUsedPercent: null,
    autoEnable: null,
  }
}

export function isExplicitOffAutoRule(rule: PriorityAutoRule): boolean {
  return !rule.stopOnReset && rule.stopAtUsedPercent === null && rule.autoEnable === null
}

export function priorityAutoRuleForm(rule?: PriorityAutoRule | null): PriorityAutoRuleForm {
  const window: PriorityAutoWindow = rule?.window ?? 'weekly'
  return {
    window,
    stopOnReset: rule?.stopOnReset ?? false,
    stopAtEnabled: rule?.stopAtUsedPercent !== null && rule?.stopAtUsedPercent !== undefined,
    stopAtUsedPercent: String(rule?.stopAtUsedPercent ?? 85),
    autoEnableEnabled: Boolean(rule?.autoEnable),
    autoEnableTargetMode: rule?.autoEnable?.targetMode ?? 'enabled',
    autoEnableLeadHours: String(rule?.autoEnable?.leadHours ?? defaultLeadHoursForWindow(window)),
    autoEnableMaxUsedPercent: String(rule?.autoEnable?.maxUsedPercent ?? 60),
  }
}

export function autoRuleFromForm(form: PriorityAutoRuleForm): PriorityAutoRule {
  return {
    window: form.window,
    stopOnReset: form.stopOnReset,
    stopAtUsedPercent: form.stopAtEnabled ? Number(form.stopAtUsedPercent) : null,
    autoEnable: form.autoEnableEnabled
      ? {
          targetMode: form.autoEnableTargetMode,
          leadHours: Number(form.autoEnableLeadHours),
          maxUsedPercent: Number(form.autoEnableMaxUsedPercent),
        }
      : null,
  }
}

export function priorityAutoRuleErrorKey(form: PriorityAutoRuleForm): PriorityAutoRuleErrorKey | null {
  let stopAt: number | null = null
  if (form.stopAtEnabled) {
    const parsed = Number(form.stopAtUsedPercent)
    if (!form.stopAtUsedPercent.trim() || !Number.isInteger(parsed) || parsed < 1 || parsed > 100)
      return 'stop_at_used_percent'
    stopAt = parsed
  }
  if (form.autoEnableEnabled) {
    const maxLead = maxLeadHoursForWindow(form.window)
    const leadHours = Number(form.autoEnableLeadHours)
    if (!form.autoEnableLeadHours.trim() || !Number.isInteger(leadHours) || leadHours < 1 || leadHours > maxLead)
      return 'lead_hours'
    const maxUsed = Number(form.autoEnableMaxUsedPercent)
    if (!form.autoEnableMaxUsedPercent.trim() || !Number.isInteger(maxUsed) || maxUsed < 1 || maxUsed > 100)
      return 'max_used_percent'
    if (stopAt !== null && maxUsed > stopAt)
      return 'threshold_order'
  }
  return null
}

export function priorityAutoRulesEqual(left: PriorityAutoRule | null, right: PriorityAutoRule | null): boolean {
  if (left === right)
    return true
  if (!left || !right)
    return false
  return left.window === right.window
    && left.stopOnReset === right.stopOnReset
    && left.stopAtUsedPercent === right.stopAtUsedPercent
    && left.autoEnable?.targetMode === right.autoEnable?.targetMode
    && left.autoEnable?.leadHours === right.autoEnable?.leadHours
    && left.autoEnable?.maxUsedPercent === right.autoEnable?.maxUsedPercent
}
