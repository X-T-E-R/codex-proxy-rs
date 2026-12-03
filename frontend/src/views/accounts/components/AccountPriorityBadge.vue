<script setup lang="ts">
import type { AccountPrioritySummary } from '@/api'

import { Ban, PauseCircle, Zap } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

const props = defineProps<{
  summary: AccountPrioritySummary
}>()

const emit = defineEmits<{
  click: []
}>()

const { t } = useI18n({ useScope: 'global' })

const badge = computed(() => {
  const { effectiveMode, autoHold, autoActive, reason } = props.summary
  if (autoHold) {
    return {
      label: t('accounts.priority.badge.autoPaused'),
      tone: 'bg-cp-warning-container text-cp-warning-on-container',
      kind: 'paused' as const,
      title: reason === 'quota_ceiling'
        ? t('accounts.priority.status.quotaCeiling')
        : t('accounts.priority.status.quotaReset'),
    }
  }
  switch (effectiveMode) {
    case 'ultrafast':
      return {
        label: t('settings.priority.modes.ultrafast'),
        tone: 'bg-cp-orange-container text-cp-orange-on-container',
        kind: 'ultrafast' as const,
        title: autoActive
          ? t('accounts.priority.status.autoEnabled', { mode: t('settings.priority.modes.ultrafast') })
          : t('settings.priority.modes.ultrafast'),
      }
    case 'enabled':
      return {
        label: t('settings.priority.modes.fast'),
        tone: 'bg-cp-blue-container text-cp-blue-on-container',
        kind: 'fast' as const,
        title: autoActive
          ? t('accounts.priority.status.autoEnabled', { mode: t('settings.priority.modes.fast') })
          : t('settings.priority.modes.fast'),
      }
    case 'disabled':
      return {
        label: t('common.status.disabled'),
        tone: 'bg-cp-fill-tertiary text-cp-text-secondary',
        kind: 'disabled' as const,
        title: reason === 'global_disabled'
          ? t('accounts.priority.status.globalDisabled')
          : t('common.status.disabled'),
      }
    default:
      return {
        label: t('common.values.default'),
        tone: 'bg-cp-fill-quaternary text-cp-text-tertiary',
        kind: 'default' as const,
        title: t('accounts.priority.badge.openConfig'),
      }
  }
})
</script>

<template>
  <button
    type="button"
    class="inline-flex h-5.5 max-w-full cursor-pointer items-center justify-center gap-1 rounded-full border-0 px-2 text-cp-xs leading-none font-bold whitespace-nowrap shadow-cp-tertiary transition hover:opacity-85 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-cp-primary"
    :class="badge.tone"
    :title="badge.title"
    :aria-label="`${t('accounts.priority.title')}: ${badge.label}`"
    @click.stop="emit('click')"
  >
    <PauseCircle v-if="badge.kind === 'paused'" class="size-3 shrink-0" aria-hidden="true" />
    <span v-else-if="badge.kind === 'ultrafast'" class="inline-flex shrink-0 items-center -space-x-1" aria-hidden="true">
      <Zap class="size-3 fill-current" />
      <Zap class="size-3 fill-current" />
    </span>
    <Zap v-else-if="badge.kind === 'fast'" class="size-3 shrink-0 fill-current" aria-hidden="true" />
    <Ban v-else-if="badge.kind === 'disabled'" class="size-3 shrink-0" aria-hidden="true" />
    <span class="truncate">{{ badge.label }}</span>
    <span
      v-if="summary.autoActive"
      class="size-1.5 shrink-0 rounded-full bg-current opacity-75"
      aria-hidden="true"
    />
  </button>
</template>
