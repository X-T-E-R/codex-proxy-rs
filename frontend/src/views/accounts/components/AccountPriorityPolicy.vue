<script setup lang="ts">
import type { Account, FastMode, PriorityAutoWindow } from '@/api'

import { ZButton, ZEmpty, ZIconButton, ZPopover, ZSegmented, ZSkeleton } from '@codex-proxy/ui'

import { CircleAlert, RefreshCw, RotateCcw, Save, TriangleAlert, Undo2 } from '@lucide/vue'

import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { maxLeadHoursForWindow } from '@/views/settings/components/priority/model'
import PriorityAutoRuleFields from '@/views/settings/components/priority/PriorityAutoRuleFields.vue'
import { useAccountPriorityPolicy } from '../composables/useAccountPriorityPolicy'

const props = withDefaults(
  defineProps<{
    account: Account
    embedded?: boolean
  }>(),
  {
    embedded: false,
  },
)

const { t } = useI18n({ useScope: 'global' })

const {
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
  status,
  load,
  save,
  reset,
  clearAutoHold,
} = useAccountPriorityPolicy({ accountId: () => props.account.id })

const modeOptions = computed(() => [
  { label: t('accounts.priority.modes.inherit'), value: 'inherit' as const },
  { label: t('common.values.default'), value: 'default' as const },
  { label: t('settings.priority.modes.fast'), value: 'enabled' as const },
  { label: t('settings.priority.modes.ultrafast'), value: 'ultrafast' as const },
  { label: t('common.status.disabled'), value: 'disabled' as const },
])

const ruleScopeOptions = computed(() => [
  { label: t('accounts.priority.modes.inherit'), value: 'inherit' as const },
  { label: t('accounts.priority.autoRuleModes.off'), value: 'off' as const },
  { label: t('accounts.priority.autoRuleModes.custom'), value: 'custom' as const },
])

function modeLabel(value: FastMode) {
  switch (value) {
    case 'enabled': return t('settings.priority.modes.fast')
    case 'ultrafast': return t('settings.priority.modes.ultrafast')
    case 'disabled': return t('common.status.disabled')
    default: return t('common.values.default')
  }
}

function windowLabel(value: PriorityAutoWindow) {
  return value === 'weekly'
    ? t('settings.priority.autoRule.windows.weekly')
    : t('settings.priority.autoRule.windows.5h')
}

const effectiveLabel = computed(() => modeLabel(effectiveMode.value))

const reasonText = computed(() => {
  switch (status.value?.reason) {
    case 'manual': return t('accounts.priority.status.manual')
    case 'global_disabled': return t('accounts.priority.status.globalDisabled')
    case 'awaiting_baseline': return t('accounts.priority.status.awaitingBaseline')
    case 'armed': return t('accounts.priority.status.armed')
    case 'auto_enabled': return t('accounts.priority.status.autoEnabled', { mode: effectiveLabel.value })
    case 'quota_reset': return t('accounts.priority.status.quotaReset')
    case 'quota_ceiling': return t('accounts.priority.status.quotaCeiling')
    default: return t('accounts.priority.status.off')
  }
})

const checkpointSummary = computed(() => {
  const checkpoint = status.value?.checkpoint
  if (!checkpoint)
    return ''
  return t('accounts.priority.checkpointSummary', {
    window: windowLabel(checkpoint.window),
    used: `${Math.round(checkpoint.usedPercent)}%`,
    reset: checkpoint.resetAtDisplay,
  })
})

const holdBannerText = computed(() => {
  if (!status.value?.autoHold)
    return ''
  if (status.value.autoActive)
    return t('accounts.priority.storedHoldWhileAutoActive')
  if (status.value.autoHold === 'quota_ceiling')
    return t('accounts.priority.status.quotaCeiling')
  return t('accounts.priority.status.quotaReset')
})

const statusTone = computed(() => {
  if (status.value?.autoHold)
    return 'text-cp-warning-text'
  if (status.value?.autoActive || status.value?.reason === 'armed')
    return 'text-cp-success-text'
  return 'text-cp-text-secondary'
})

const validationText = computed(() => {
  switch (validation.value) {
    case 'lead_hours':
      return t('settings.priority.validation.leadHours', { max: maxLeadHoursForWindow(form.value.window) })
    case 'max_used_percent':
      return t('settings.priority.validation.maxUsedPercent')
    case 'stop_at_used_percent':
      return t('settings.priority.validation.stopAtUsedPercent')
    case 'threshold_order':
      return t('settings.priority.validation.thresholdOrder')
    default:
      return ''
  }
})
</script>

<template>
  <component
    :is="embedded ? 'div' : 'section'"
    :class="embedded ? 'grid gap-3.5' : 'rounded-lg bg-cp-bg-container p-4 shadow-cp-tertiary lg:col-span-2'"
    :aria-label="t('accounts.priority.title')"
  >
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div class="min-w-0">
        <div class="flex items-center gap-1">
          <h3 v-if="!embedded" class="m-0 text-cp-lg font-heavy text-cp-text">
            {{ t('accounts.priority.title') }}
          </h3>
          <span v-else class="text-cp-sm font-heavy text-cp-text-quaternary">
            {{ t('accounts.priority.policySettings') }}
          </span>
          <ZPopover class="-my-1" trigger="hover-click" placement="top-start">
            <template #reference="{ open }">
              <ZIconButton
                :aria-label="t('accounts.priority.help.label')"
                :title="undefined"
                :aria-expanded="open"
                class="size-6! hover:bg-transparent! active:bg-transparent!"
              >
                <CircleAlert class="size-3.5" aria-hidden="true" />
              </ZIconButton>
            </template>
            <div class="grid max-w-72 gap-2 px-3 py-2 text-cp-sm leading-relaxed text-cp-text-secondary">
              <p>{{ t('accounts.priority.help.baseline') }}</p>
              <p>{{ t('accounts.priority.help.inherit') }}</p>
              <p>{{ t('accounts.priority.help.percent') }}</p>
            </div>
          </ZPopover>
          <ZIconButton
            v-if="policy"
            :aria-label="t('accounts.priority.refresh')"
            :loading="loading"
            :disabled="saving"
            @click="load(dirty)"
          >
            <template #loading>
              <RefreshCw class="size-3.5 animate-spin motion-reduce:animate-none" />
            </template>
            <RefreshCw class="size-3.5" />
          </ZIconButton>
        </div>
        <p v-if="policy" class="m-0 mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-0.5 text-cp-xs font-emphasis">
          <span class="text-cp-text-secondary">
            {{ t('accounts.priority.effective', { mode: effectiveLabel }) }}
          </span>
          <span aria-hidden="true" class="text-cp-text-quaternary">·</span>
          <span :class="statusTone">{{ reasonText }}</span>
          <template v-if="checkpointSummary">
            <span aria-hidden="true" class="text-cp-text-quaternary">·</span>
            <span class="font-mono text-cp-text-tertiary tabular-nums">{{ checkpointSummary }}</span>
          </template>
        </p>
      </div>
    </div>

    <div v-if="loading && !policy" class="mt-2 grid gap-3" role="status" aria-busy="true">
      <span class="sr-only">{{ t('common.status.loading') }}</span>
      <ZSkeleton class="h-cp-control w-full max-w-md" />
      <ZSkeleton class="h-cp-control w-64 max-w-full" />
    </div>

    <ZEmpty
      v-else-if="loadError"
      :title="t('accounts.priority.loadFailed')"
      :description="loadError"
      :icon="TriangleAlert"
      size="small"
      surface="none"
      role="alert"
    >
      <template #action>
        <ZButton size="small" variant="plain" :loading="loading" @click="load()">
          {{ t('common.actions.retry') }}
        </ZButton>
      </template>
    </ZEmpty>

    <template v-else-if="policy">
      <div
        v-if="status?.autoHold"
        class="flex flex-wrap items-center justify-between gap-2.5 rounded-cp-lg bg-cp-warning-container px-3.5 py-2.5"
        role="status"
      >
        <span class="text-cp-xs font-emphasis text-cp-warning-on-container">
          {{ holdBannerText }}
        </span>
        <ZButton
          size="small"
          :loading="clearingHold"
          :disabled="saving || clearingHold"
          @click="clearAutoHold"
        >
          <template #icon>
            <RotateCcw class="size-3.5" />
          </template>
          {{ t('accounts.priority.clearAutoHold') }}
        </ZButton>
      </div>

      <p v-if="conflict" role="status" class="m-0 text-cp-xs font-emphasis text-cp-warning">
        {{ t('accounts.priority.conflict') }}
      </p>

      <div class="grid gap-3">
        <div class="grid min-w-0 gap-1.5">
          <span class="text-[10px] font-bold text-cp-text-quaternary">
            {{ t('accounts.priority.modeLabel') }}
          </span>
          <ZSegmented
            v-model="mode"
            class="w-full max-w-lg"
            :aria-label="t('accounts.priority.modeAria')"
            :options="modeOptions"
            :disabled="saving"
          />
        </div>

        <div class="grid min-w-0 gap-1.5">
          <span class="text-[10px] font-bold text-cp-text-quaternary">
            {{ t('accounts.priority.autoRuleLabel') }}
          </span>
          <ZSegmented
            v-model="ruleScope"
            class="w-72 max-w-full"
            :aria-label="t('accounts.priority.autoRuleAria')"
            :options="ruleScopeOptions"
            :disabled="saving"
          />
          <p v-if="mode !== 'inherit'" class="m-0 text-cp-xs text-cp-text-tertiary">
            {{ t('accounts.priority.manualModeHint') }}
          </p>
        </div>

        <PriorityAutoRuleFields
          v-if="ruleScope === 'custom'"
          v-model="form"
          :disabled="saving"
        />
      </div>

      <p v-if="validationText" class="m-0 text-cp-xs text-cp-error-text" role="alert">
        {{ validationText }}
      </p>

      <div class="flex items-center justify-end gap-2">
        <span v-if="dirty" class="size-1.5 shrink-0 rounded-full bg-cp-warning" aria-hidden="true" />
        <ZIconButton
          v-if="dirty"
          :aria-label="t('accounts.priority.undo')"
          variant="solid"
          :disabled="saving"
          @click="reset"
        >
          <Undo2 class="size-4" />
        </ZIconButton>
        <ZButton type="primary" :loading="saving" :disabled="saving || !dirty || !!validation" @click="save">
          <template #icon>
            <Save class="size-4" />
          </template>
          {{ t('accounts.priority.save') }}
        </ZButton>
      </div>
    </template>
  </component>
</template>
