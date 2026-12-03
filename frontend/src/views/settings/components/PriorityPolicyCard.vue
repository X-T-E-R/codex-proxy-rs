<script setup lang="ts">
import { ZButton, ZCard, ZEmpty, ZIconButton, ZPopover, ZSegmented, ZSkeleton } from '@codex-proxy/ui'

import { CircleAlert, RotateCcw, Save, TriangleAlert, Undo2 } from '@lucide/vue'

import { computed, onMounted } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGlobalPriorityPolicy } from '../composables/useGlobalPriorityPolicy'
import { maxLeadHoursForWindow } from './priority/model'
import PriorityAutoRuleFields from './priority/PriorityAutoRuleFields.vue'

const { t } = useI18n({ useScope: 'global' })

const {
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
} = useGlobalPriorityPolicy()

const modeOptions = computed(() => [
  { label: t('common.values.default'), value: 'default' as const },
  { label: t('settings.priority.modes.fast'), value: 'enabled' as const },
  { label: t('settings.priority.modes.ultrafast'), value: 'ultrafast' as const },
  { label: t('common.status.disabled'), value: 'disabled' as const },
])

const modeHelp = computed(() => {
  switch (mode.value) {
    case 'enabled': return t('settings.priority.modeHelp.enabled')
    case 'ultrafast': return t('settings.priority.modeHelp.ultrafast')
    case 'disabled': return t('settings.priority.modeHelp.disabled')
    default: return t('settings.priority.modeHelp.default')
  }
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

onMounted(() => {
  void load()
})
</script>

<template>
  <ZCard :title="t('settings.priority.title')">
    <template #description>
      <span class="inline-flex items-center gap-1">
        {{ t('settings.priority.description') }}
        <ZPopover class="-my-1" trigger="hover-click" placement="top-start">
          <template #reference="{ open }">
            <ZIconButton
              :aria-label="t('settings.priority.help.label')"
              :title="undefined"
              :aria-expanded="open"
              class="size-6! hover:bg-transparent! active:bg-transparent!"
            >
              <CircleAlert class="size-3.5" aria-hidden="true" />
            </ZIconButton>
          </template>
          <div class="grid max-w-72 gap-2 px-3 py-2 text-cp-sm leading-relaxed text-cp-text-secondary">
            <p>{{ t('settings.priority.help.groupCap') }}</p>
            <p>{{ t('settings.priority.help.explicitTier') }}</p>
            <p>{{ t('settings.priority.help.scope') }}</p>
          </div>
        </ZPopover>
      </span>
    </template>

    <div v-if="loading" class="grid max-w-6xl gap-3" role="status" aria-busy="true">
      <span class="sr-only">{{ t('common.status.loading') }}</span>
      <ZSkeleton class="h-cp-control w-88 max-w-full" />
      <ZSkeleton shape="text" class="w-64 max-w-full opacity-70" />
    </div>

    <ZEmpty
      v-else-if="loadError"
      :title="t('settings.priority.loadFailed')"
      :description="loadError"
      :icon="TriangleAlert"
      surface="none"
      role="alert"
    >
      <template #action>
        <ZButton :loading="loading" @click="load()">
          {{ t('common.actions.retry') }}
        </ZButton>
      </template>
    </ZEmpty>

    <div v-else class="grid max-w-6xl gap-4">
      <div class="flex flex-wrap items-start justify-between gap-4">
        <div class="grid min-w-0 gap-2">
          <ZSegmented
            v-model="mode"
            class="w-96 max-w-full"
            :aria-label="t('settings.priority.title')"
            :options="modeOptions"
            :disabled="saving"
          />
          <p class="m-0 text-cp-sm text-cp-text-secondary">
            {{ modeHelp }}
          </p>
        </div>
        <div class="flex items-center gap-2">
          <span v-if="dirty" class="size-1.5 shrink-0 rounded-full bg-cp-warning" aria-hidden="true" />
          <ZIconButton
            v-if="dirty"
            :aria-label="t('settings.priority.undo')"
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
            {{ t('settings.priority.save') }}
          </ZButton>
        </div>
      </div>

      <div
        v-if="activeAutoHoldCount > 0"
        class="flex flex-wrap items-center justify-between gap-3 rounded-cp-lg bg-cp-warning-container px-3.5 py-2.5"
        role="status"
      >
        <span class="text-cp-sm font-emphasis text-cp-warning-on-container">
          {{ t('settings.priority.activeAutoHolds', { count: activeAutoHoldCount }) }}
        </span>
        <ZButton
          size="small"
          :loading="clearingHolds"
          :disabled="saving || clearingHolds"
          @click="clearAllAutoHolds"
        >
          <template #icon>
            <RotateCcw class="size-3.5" />
          </template>
          {{ t('settings.priority.clearAllAutoHolds') }}
        </ZButton>
      </div>

      <div class="grid gap-2">
        <div class="flex items-baseline justify-between gap-2">
          <span class="text-cp-sm font-heavy text-cp-text">
            {{ t('settings.priority.autoRule.title') }}
          </span>
          <span class="text-cp-xs text-cp-text-tertiary">
            {{ t('settings.priority.autoRule.globalHint') }}
          </span>
        </div>
        <PriorityAutoRuleFields v-model="form" :disabled="saving" />
      </div>

      <p v-if="validationText" class="m-0 text-cp-sm text-cp-error-text" role="alert">
        {{ validationText }}
      </p>
      <p v-if="conflict" role="status" class="m-0 text-cp-sm font-emphasis text-cp-warning">
        {{ t('settings.priority.conflict') }}
      </p>
    </div>
  </ZCard>
</template>
