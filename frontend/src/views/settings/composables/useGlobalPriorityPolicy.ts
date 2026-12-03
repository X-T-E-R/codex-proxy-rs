import type { PriorityAutoRuleForm } from '../components/priority/model'
import type { FastMode, GlobalPriorityPolicy, PriorityAutoRule } from '@/api'
import { computed, ref, shallowRef } from 'vue'
import { clearGlobalPriorityAutoHolds, getGlobalPriorityPolicy, updateGlobalPriorityPolicy } from '@/api'
import { ApiError } from '@/api/request'

import { t } from '@/i18n'
import { notification as ZNotification } from '@/utils/notification'
import { errorMessage } from '@/utils/operation'
import {
  autoRuleFromForm,
  priorityAutoRuleErrorKey,
  priorityAutoRuleForm,
  priorityAutoRulesEqual,
} from '../components/priority/model'

export function useGlobalPriorityPolicy() {
  const policy = shallowRef<GlobalPriorityPolicy>()
  const savedMode = shallowRef<FastMode>()
  const savedRule = shallowRef<PriorityAutoRule>()
  const mode = shallowRef<FastMode>('default')
  const form = ref<PriorityAutoRuleForm>(priorityAutoRuleForm())
  const loading = shallowRef(true)
  const saving = shallowRef(false)
  const clearingHolds = shallowRef(false)
  const loadError = shallowRef('')
  const conflict = shallowRef(false)
  let loadSequence = 0

  const validation = computed(() => priorityAutoRuleErrorKey(form.value))
  const draftRule = computed(() => autoRuleFromForm(form.value))
  const activeAutoHoldCount = computed(() => policy.value?.activeAutoHoldCount ?? 0)
  const dirty = computed(() => savedMode.value !== undefined && savedRule.value !== undefined
    && (mode.value !== savedMode.value || !priorityAutoRulesEqual(draftRule.value, savedRule.value)))

  // 统一以服务端返回值为准；保留草稿时只更新版本和已保存值
  function apply(next: GlobalPriorityPolicy, keepDraft = false) {
    const draftMode = keepDraft ? mode.value : next.mode
    const nextForm = keepDraft ? form.value : priorityAutoRuleForm(next.autoRule)
    policy.value = next
    savedMode.value = next.mode
    savedRule.value = next.autoRule
    mode.value = draftMode
    form.value = nextForm
  }

  async function load(keepDraft = false) {
    const sequence = ++loadSequence
    loadError.value = ''
    try {
      const next = await getGlobalPriorityPolicy({ silent: true })
      if (sequence === loadSequence)
        apply(next, keepDraft)
    }
    catch (cause: unknown) {
      if (sequence !== loadSequence)
        return
      if (policy.value)
        ZNotification.error({ message: errorMessage(cause, t('settings.priority.loadFailed')) })
      else
        loadError.value = errorMessage(cause)
    }
    finally {
      if (sequence === loadSequence)
        loading.value = false
    }
  }

  function reset() {
    if (savedMode.value === undefined || !savedRule.value)
      return
    mode.value = savedMode.value
    form.value = priorityAutoRuleForm(savedRule.value)
    conflict.value = false
  }

  async function save() {
    const current = policy.value
    if (!current || saving.value || !dirty.value || validation.value)
      return
    saving.value = true
    conflict.value = false
    try {
      const next = await updateGlobalPriorityPolicy({
        expectedRevision: current.revision,
        mode: mode.value,
        autoRule: draftRule.value,
      }, { silent: true })
      apply(next)
      ZNotification.success({ message: t('settings.priority.saved') })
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

  async function clearAllAutoHolds() {
    if (clearingHolds.value || saving.value || activeAutoHoldCount.value === 0)
      return
    clearingHolds.value = true
    try {
      const result = await clearGlobalPriorityAutoHolds({ silent: true })
      await load(dirty.value)
      ZNotification.success({
        message: t('settings.priority.clearedAutoHolds', { count: result.clearedCount }),
      })
    }
    catch (cause: unknown) {
      ZNotification.error({ message: errorMessage(cause) })
    }
    finally {
      clearingHolds.value = false
    }
  }

  return {
    mode,
    form,
    loading,
    saving,
    clearingHolds,
    loadError,
    conflict,
    dirty,
    validation,
    activeAutoHoldCount,
    load,
    save,
    reset,
    clearAllAutoHolds,
  }
}
