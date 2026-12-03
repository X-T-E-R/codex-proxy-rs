<script setup lang="ts">
import type { PriorityAutoRuleForm } from './model'
import { ZForm, ZFormItem, ZInput, ZSegmented, ZSwitch } from '@codex-proxy/ui'
import { computed, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { defaultLeadHoursForWindow, maxLeadHoursForWindow } from './model'

defineProps<{ disabled?: boolean }>()
const form = defineModel<PriorityAutoRuleForm>({ required: true })

const { t } = useI18n({ useScope: 'global' })

const windowOptions = computed(() => [
  { label: t('settings.priority.autoRule.windows.weekly'), value: 'weekly' as const },
  { label: t('settings.priority.autoRule.windows.5h'), value: '5h' as const },
])

const targetModeOptions = computed(() => [
  { label: t('settings.priority.modes.fast'), value: 'enabled' as const },
  { label: t('settings.priority.modes.ultrafast'), value: 'ultrafast' as const },
])

const maxLeadHours = computed(() => maxLeadHoursForWindow(form.value.window))

// 切换窗口时自动收拢超界提前小时数，避免从 7d 切到 5h 残留非法 24h
watch(() => form.value.window, (nextWindow) => {
  const limit = maxLeadHoursForWindow(nextWindow)
  const current = Number(form.value.autoEnableLeadHours)
  if (!Number.isInteger(current) || current < 1 || current > limit)
    form.value.autoEnableLeadHours = String(defaultLeadHoursForWindow(nextWindow))
})
</script>

<template>
  <div class="grid gap-3 rounded-cp-lg bg-cp-fill-quaternary p-3.5">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <span class="text-cp-xs font-heavy text-cp-text-secondary">
        {{ t('settings.priority.autoRule.windowLabel') }}
      </span>
      <ZSegmented
        v-model="form.window"
        class="w-56 max-w-full"
        :aria-label="t('settings.priority.autoRule.windowLabel')"
        :options="windowOptions"
        :disabled="disabled"
      />
    </div>

    <div class="grid gap-2.5 border-t border-cp-border-secondary pt-3">
      <ZSwitch
        v-model="form.autoEnableEnabled"
        :label="t('settings.priority.autoRule.autoEnableToggle')"
        :disabled="disabled"
      />
      <ZForm v-if="form.autoEnableEnabled" class="sm:grid-cols-3 sm:items-end">
        <ZFormItem :label="t('settings.priority.autoRule.targetMode')">
          <ZSegmented
            v-model="form.autoEnableTargetMode"
            class="w-full"
            :aria-label="t('settings.priority.autoRule.targetMode')"
            :options="targetModeOptions"
            :disabled="disabled"
          />
        </ZFormItem>
        <ZFormItem :label="t('settings.priority.autoRule.leadHours')">
          <ZInput
            v-model="form.autoEnableLeadHours"
            :disabled="disabled"
            type="number"
            min="1"
            :max="maxLeadHours"
            step="1"
            :aria-label="t('settings.priority.autoRule.leadHours')"
          >
            <template #suffix>
              <span class="text-cp-sm">{{ t('settings.priority.autoRule.hoursUnit') }}</span>
            </template>
          </ZInput>
        </ZFormItem>
        <ZFormItem :label="t('settings.priority.autoRule.maxUsedPercent')">
          <ZInput
            v-model="form.autoEnableMaxUsedPercent"
            :disabled="disabled"
            type="number"
            min="1"
            max="100"
            step="1"
            :aria-label="t('settings.priority.autoRule.maxUsedPercent')"
          >
            <template #suffix>
              <span class="text-cp-sm">%</span>
            </template>
          </ZInput>
        </ZFormItem>
      </ZForm>
    </div>

    <div class="grid gap-2.5 border-t border-cp-border-secondary pt-3">
      <div class="flex flex-wrap items-center gap-x-5 gap-y-2">
        <ZSwitch
          v-model="form.stopOnReset"
          :label="t('settings.priority.autoRule.stopOnReset')"
          :disabled="disabled"
        />
        <ZSwitch
          v-model="form.stopAtEnabled"
          :label="t('settings.priority.autoRule.stopAtToggle')"
          :disabled="disabled"
        />
      </div>
      <ZForm v-if="form.stopAtEnabled" class="sm:max-w-52">
        <ZFormItem :label="t('settings.priority.autoRule.stopAtUsedPercent')">
          <ZInput
            v-model="form.stopAtUsedPercent"
            :disabled="disabled"
            type="number"
            min="1"
            max="100"
            step="1"
            :aria-label="t('settings.priority.autoRule.stopAtUsedPercent')"
          >
            <template #suffix>
              <span class="text-cp-sm">%</span>
            </template>
          </ZInput>
        </ZFormItem>
      </ZForm>
    </div>
  </div>
</template>
