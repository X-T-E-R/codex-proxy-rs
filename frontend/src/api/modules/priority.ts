import type { RequestOptions } from '../request'
import type { FastMode } from './groups'
import request from '../request'

export type AccountPriorityMode = 'inherit' | 'default' | 'enabled' | 'ultrafast' | 'disabled'

export type PriorityAutoWindow = 'weekly' | '5h'

export type PriorityAutoEnableTarget = 'enabled' | 'ultrafast'

export type PriorityAutoHold = 'quota_reset' | 'quota_ceiling'

export type PriorityStatusReason
  = | 'off'
    | 'manual'
    | 'global_disabled'
    | 'awaiting_baseline'
    | 'armed'
    | 'auto_enabled'
    | 'quota_reset'
    | 'quota_ceiling'

export interface PriorityAutoEnableRule {
  targetMode: PriorityAutoEnableTarget
  leadHours: number
  maxUsedPercent: number
}

export interface PriorityAutoRule {
  window: PriorityAutoWindow
  stopOnReset: boolean
  stopAtUsedPercent: number | null
  autoEnable: PriorityAutoEnableRule | null
}

export interface GlobalPriorityPolicy {
  revision: number
  mode: FastMode
  autoRule: PriorityAutoRule
  activeAutoHoldCount: number
}

export interface PriorityCheckpointSummary {
  window: PriorityAutoWindow
  observedAt: string
  resetAt: string
  resetAtDisplay: string
  usedPercent: number
}

export interface AccountPriorityStatus {
  armed: boolean
  autoActive: boolean
  autoHold: PriorityAutoHold | null
  autoHoldResetAt: string | null
  autoHoldAt: string | null
  lastObservedAt: string | null
  checkpoint: PriorityCheckpointSummary | null
  reason: PriorityStatusReason
}

export interface AccountPriorityPolicy {
  accountId: string
  revision: number
  mode: AccountPriorityMode
  /** null 表示继承全局规则 */
  autoRule: PriorityAutoRule | null
  effectiveAutoRule: PriorityAutoRule
  effectiveMode: FastMode
  global: GlobalPriorityPolicy
  status: AccountPriorityStatus
}

export interface AccountPrioritySummary {
  mode: AccountPriorityMode
  effectiveMode: FastMode
  autoHold: PriorityAutoHold | null
  autoActive: boolean
  reason: PriorityStatusReason
}

export interface ClearAutoHoldsResponse {
  clearedCount: number
}

interface GlobalPriorityPolicyUpdate {
  expectedRevision: number
  mode: FastMode
  autoRule: PriorityAutoRule
}

interface AccountPriorityPolicyParams {
  accountId: string
}

interface AccountPriorityPolicyUpdate extends AccountPriorityPolicyParams {
  expectedRevision: number
  mode: AccountPriorityMode
  autoRule: PriorityAutoRule | null
}

export function getGlobalPriorityPolicy(options: RequestOptions = {}) {
  return request<GlobalPriorityPolicy>({
    url: '/api/admin/priority-policy',
    method: 'GET',
    ...options,
  })
}

export function updateGlobalPriorityPolicy(data: GlobalPriorityPolicyUpdate, options: RequestOptions = {}) {
  return request<GlobalPriorityPolicy>({
    url: '/api/admin/priority-policy/update',
    method: 'POST',
    data,
    ...options,
  })
}

export function clearGlobalPriorityAutoHolds(options: RequestOptions = {}) {
  return request<ClearAutoHoldsResponse>({
    url: '/api/admin/priority-policy/clear-auto-holds',
    method: 'POST',
    data: {},
    ...options,
  })
}

export function getAccountPriorityPolicy(data: AccountPriorityPolicyParams, options: RequestOptions = {}) {
  return request<AccountPriorityPolicy>({
    url: '/api/admin/accounts/priority-policy',
    method: 'GET',
    params: data,
    ...options,
  })
}

export function updateAccountPriorityPolicy(data: AccountPriorityPolicyUpdate, options: RequestOptions = {}) {
  return request<AccountPriorityPolicy>({
    url: '/api/admin/accounts/priority-policy/update',
    method: 'POST',
    data,
    ...options,
  })
}

export function clearAccountPriorityAutoHold(data: AccountPriorityPolicyParams, options: RequestOptions = {}) {
  return request<AccountPriorityPolicy>({
    url: '/api/admin/accounts/priority-policy/clear-auto-hold',
    method: 'POST',
    data,
    ...options,
  })
}
