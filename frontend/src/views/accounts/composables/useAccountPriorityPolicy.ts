import type { AccountPriorityMode, AccountPriorityPolicy, AccountPrioritySummary, PriorityAutoRule } from '@/api'
import type { PriorityAutoRuleForm } from '@/views/settings/components/priority/model'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { clearAccountPriorityAutoHold, getAccountPriorityPolicy, updateAccountPriorityPolicy } from '@/api'
import { ApiError } from '@/api/request'

import { t } from '@/i18n'
import { notification as ZNotification } from '@/utils/notification'
import { errorMessage } from '@/utils/operation'
import {
  autoRuleFromForm,
  explicitOffAutoRule,
  isExplicitOffAutoRule,
  priorityAutoRuleErrorKey,
  priorityAutoRuleForm,
  priorityAutoRulesEqual,
} from '@/views/settings/components/priority/model'

export type AccountAutoRuleScope = 'inherit' | 'off' | 'custom'

interface AccountPriorityDraft {
  mode: AccountPriorityMode
  autoRule: PriorityAutoRule | null
}

type PrioritySyncListener = (next: AccountPriorityPolicy) => void
type PrioritySummaryListener = (accountId: string, summary: AccountPrioritySummary) => void

const syncListeners = new Map<string, Set<PrioritySyncListener>>()
const summaryListeners = new Set<PrioritySummaryListener>()

export function subscribeAccountPrioritySummary(listener: PrioritySummaryListener) {
  summaryListeners.add(listener)
  return () => {
    summaryListeners.delete(listener)
  }
}

export function summaryFromAccountPriorityPolicy(policy: AccountPriorityPolicy): AccountPrioritySummary {
  const effectiveHold = policy.mode === 'inherit' && policy.global.mode !== 'disabled' && !policy.status.autoActive
    ? policy.status.autoHold
    : null
  return {
    mode: policy.mode,
    effectiveMode: policy.effectiveMode,
    autoHold: effectiveHold,
    autoActive: policy.status.autoActive,
    reason: policy.status.reason,
  }
}

function registerPriorityListener(accountId: string, listener: PrioritySyncListener) {
  let set = syncListeners.get(accountId)
  if (!set) {
    set = new Set()
    syncListeners.set(accountId, set)
  }
  set.add(listener)
}

function unregisterPriorityListener(accountId: string, listener: PrioritySyncListener) {
  const set = syncListeners.get(accountId)
  if (set) {
    set.delete(listener)
    if (set.size === 0)
      syncListeners.delete(accountId)
  }
}

function broadcastPriorityPolicy(accountId: string, next: AccountPriorityPolicy, sourceListener: PrioritySyncListener) {
  const set = syncListeners.get(accountId)
  if (set) {
    for (const listener of set) {
      if (listener !== sourceListener)
        listener(next)
    }
  }
  const summary = summaryFromAccountPriorityPolicy(next)
  for (const listener of summaryListeners)
    listener(accountId, summary)
}

function scopeFromAutoRule(rule: PriorityAutoRule | null): AccountAutoRuleScope {
  if (rule === null)
    return 'inherit'
  return isExplicitOffAutoRule(rule) ? 'off' : 'custom'
}

export function useAccountPriorityPolicy(options: { accountId: () => string }) {
  const policy = shallowRef<AccountPriorityPolicy>()
  const saved = shallowRef<AccountPriorityDraft>()
  const mode = shallowRef<AccountPriorityMode>('inherit')
  const ruleScope = shallowRef<AccountAutoRuleScope>('inherit')
  const form = ref<PriorityAutoRuleForm>(priorityAutoRuleForm())
  const loading = shallowRef(true)
  const saving = shallowRef(false)
  const clearingHold = shallowRef(false)
  const loadError = shallowRef('')
  const conflict = shallowRef(false)
  let sequence = 0
  let controller: AbortController | undefined

  const draftAutoRule = computed<PriorityAutoRule | null>(() => {
    if (ruleScope.value === 'inherit')
      return null
    if (ruleScope.value === 'off')
      return explicitOffAutoRule(form.value.window)
    return autoRuleFromForm(form.value)
  })
  const validation = computed(() => ruleScope.value === 'custom' ? priorityAutoRuleErrorKey(form.value) : null)
  const dirty = computed(() => saved.value !== undefined
    && (mode.value !== saved.value.mode || !priorityAutoRulesEqual(draftAutoRule.value, saved.value.autoRule)))
  const effectiveMode = computed(() => policy.value?.effectiveMode ?? 'default')
  const effectiveAutoRule = computed(() => policy.value?.effectiveAutoRule ?? null)
  const status = computed(() => policy.value?.status ?? null)

  function onRemoteUpdate(next: AccountPriorityPolicy) {
    apply(next, dirty.value)
  }

  function apply(next: AccountPriorityPolicy, keepDraft = false) {
    const nextScope = scopeFromAutoRule(next.autoRule)
    const nextForm = priorityAutoRuleForm(next.autoRule ?? next.global.autoRule)
    policy.value = next
    saved.value = { mode: next.mode, autoRule: next.autoRule }
    if (!keepDraft) {
      mode.value = next.mode
      ruleScope.value = nextScope
      form.value = nextForm
    }
  }

  async function load(keepDraft = false) {
    const accountId = options.accountId()
    const current = ++sequence
    controller?.abort()
    const next = new AbortController()
    controller = next
    loadError.value = ''
    if (!policy.value)
      loading.value = true
    try {
      const result = await getAccountPriorityPolicy({ accountId }, { silent: true, signal: next.signal })
      if (current === sequence)
        apply(result, keepDraft)
    }
    catch (cause: unknown) {
      if (current !== sequence || next.signal.aborted)
        return
      if (policy.value)
        ZNotification.error({ message: errorMessage(cause, t('accounts.priority.loadFailed')) })
      else
        loadError.value = errorMessage(cause)
    }
    finally {
      if (current === sequence)
        loading.value = false
    }
  }

  function reset() {
    if (!saved.value || !policy.value)
      return
    mode.value = saved.value.mode
    ruleScope.value = scopeFromAutoRule(saved.value.autoRule)
    form.value = priorityAutoRuleForm(saved.value.autoRule ?? policy.value.global.autoRule)
    conflict.value = false
  }

  async function save() {
    const current = policy.value
    if (!current || saving.value || !dirty.value || validation.value)
      return
    saving.value = true
    conflict.value = false
    try {
      const next = await updateAccountPriorityPolicy({
        accountId: current.accountId,
        expectedRevision: current.revision,
        mode: mode.value,
        autoRule: draftAutoRule.value,
      }, { silent: true })
      apply(next)
      broadcastPriorityPolicy(current.accountId, next, onRemoteUpdate)
      ZNotification.success({ message: t('accounts.priority.saved') })
    }
    catch (cause: unknown) {
      if (cause instanceof ApiError && cause.status === 409) {
        conflict.value = true
        await load(true)
      }
      else {
        ZNotification.error({ message: errorMessage(cause) })
      }
    }
    finally {
      saving.value = false
    }
  }

  async function clearAutoHold() {
    const current = policy.value
    if (!current || clearingHold.value || saving.value || !current.status.autoHold)
      return
    clearingHold.value = true
    try {
      const next = await clearAccountPriorityAutoHold({ accountId: current.accountId }, { silent: true })
      apply(next, dirty.value)
      broadcastPriorityPolicy(current.accountId, next, onRemoteUpdate)
      ZNotification.success({ message: t('accounts.priority.clearedAutoHold') })
    }
    catch (cause: unknown) {
      ZNotification.error({ message: errorMessage(cause) })
    }
    finally {
      clearingHold.value = false
    }
  }

  let boundAccountId: string | undefined

  watch(options.accountId, (newId, oldId) => {
    if (oldId)
      unregisterPriorityListener(oldId, onRemoteUpdate)
    boundAccountId = newId
    if (newId)
      registerPriorityListener(newId, onRemoteUpdate)
    controller?.abort()
    policy.value = undefined
    saved.value = undefined
    mode.value = 'inherit'
    ruleScope.value = 'inherit'
    form.value = priorityAutoRuleForm()
    conflict.value = false
    void load()
  }, { immediate: true })

  onScopeDispose(() => {
    sequence += 1
    controller?.abort()
    if (boundAccountId)
      unregisterPriorityListener(boundAccountId, onRemoteUpdate)
  })

  return {
    policy,
    mode,
    ruleScope,
    form,
    loading,
    saving,
    clearingHold,
    loadError,
    conflict,
    dirty,
    validation,
    effectiveMode,
    effectiveAutoRule,
    status,
    load,
    save,
    reset,
    clearAutoHold,
  }
}
