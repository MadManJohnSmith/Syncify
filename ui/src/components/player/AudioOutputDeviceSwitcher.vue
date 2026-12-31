<template>
  <div
    ref="rootRef"
    class="relative inline-flex items-center"
  >
    <button
      ref="triggerRef"
      type="button"
      :class="triggerClasses"
      :title="triggerLabel"
      :aria-label="triggerLabel"
      v-bind="triggerAttrs"
      :data-testid="`${testIdPrefix}-trigger`"
      @click="toggle"
      @keydown="onTriggerKeydown"
    >
      <span
        v-if="isSwitchingOutputDevice"
        class="block h-3.5 w-3.5 border-2 border-current border-t-transparent rounded-full animate-spin"
        aria-hidden="true"
      ></span>
      <AppIcon
        v-else
        :name="ICONS.media.outputDevice"
        :size="variant === 'fullscreen' ? 'md' : 'sm'"
        :active="isOpen || !usingDefault"
      />
      <span
        v-if="fallbackReason"
        class="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-warn"
        aria-hidden="true"
      ></span>
      <span
        v-else-if="!usingDefault"
        class="absolute top-1 right-1 h-1.5 w-1.5 rounded-full bg-accent"
        aria-hidden="true"
      ></span>
    </button>

    <div
      v-if="isOpen"
      :data-testid="`${testIdPrefix}-popover`"
      class="absolute bottom-[calc(100%+8px)] w-64 max-w-[calc(100vw-1rem)] rounded-xl border border-line bg-surface shadow-lg p-2 space-y-2"
      :class="popoverClasses"
      :style="popoverStyle"
    >
      <div class="flex items-start justify-between gap-2 px-2 pt-1 pb-2 border-b border-line">
        <div class="min-w-0">
          <p class="text-[11px] font-semibold uppercase tracking-wider text-ink-2">Audio output</p>
          <p
            class="text-xs font-medium text-ink truncate"
            :data-testid="`${testIdPrefix}-active`"
          >
            {{ activeOutputLabel }}
          </p>
        </div>
        <button
          type="button"
          class="w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-elevated hover:text-ink disabled:opacity-40 disabled:cursor-not-allowed transition-colors shrink-0"
          title="Refresh output devices"
          aria-label="Refresh output devices"
          :disabled="isLoadingOutputDevices || isSwitchingOutputDevice"
          :data-testid="`${testIdPrefix}-refresh`"
          @click="refreshDevices"
        >
          <span
            v-if="isLoadingOutputDevices"
            class="block h-3.5 w-3.5 border-2 border-current border-t-transparent rounded-full animate-spin"
            aria-hidden="true"
          ></span>
          <AppIcon v-else :name="ICONS.sync.retry" size="xs" />
        </button>
      </div>

      <div
        ref="menuRef"
        v-bind="menuAttrs"
        aria-label="Audio output device"
        class="max-h-56 overflow-y-auto space-y-0.5"
        @keydown="onMenuKeydown"
      >
        <button
          type="button"
          role="menuitemradio"
          tabindex="-1"
          :aria-checked="selectedDeviceId === null"
          :disabled="isSwitchingOutputDevice"
          data-testid="output-option-default"
          class="w-full flex items-center justify-between gap-2 px-2 py-2 rounded-lg text-left text-xs transition-colors disabled:opacity-60"
          :class="selectedDeviceId === null ? 'bg-accent-soft text-accent-ink font-medium' : 'text-ink hover:bg-elevated'"
          @click="selectDevice(null)"
        >
          <span class="min-w-0 truncate">
            <span>System Default</span>
            <span v-if="defaultDeviceName" class="block text-[10px] text-ink-2 truncate">
              {{ defaultDeviceName }}
            </span>
          </span>
          <AppIcon
            v-if="selectedDeviceId === null"
            :name="ICONS.status.check"
            size="xs"
            class="shrink-0"
          />
        </button>

        <button
          v-if="disconnectedSavedDevice"
          type="button"
          role="menuitemradio"
          tabindex="-1"
          aria-checked="true"
          disabled
          data-testid="output-option-disconnected"
          class="w-full flex items-center justify-between gap-2 px-2 py-2 rounded-lg text-left text-xs bg-warn/10 text-ink opacity-80 cursor-not-allowed"
        >
          <span class="min-w-0 truncate">{{ disconnectedSavedDevice.label }}</span>
          <AppIcon :name="ICONS.status.warningOutline" size="xs" class="shrink-0 text-warn" />
        </button>

        <button
          v-for="device in devices"
          :key="device.id"
          type="button"
          role="menuitemradio"
          tabindex="-1"
          :aria-checked="selectedDeviceId === device.id"
          :disabled="isSwitchingOutputDevice"
          :data-testid="`output-option-${device.id}`"
          class="w-full flex items-center justify-between gap-2 px-2 py-2 rounded-lg text-left text-xs transition-colors disabled:opacity-60"
          :class="selectedDeviceId === device.id ? 'bg-accent-soft text-accent-ink font-medium' : 'text-ink hover:bg-elevated'"
          @click="selectDevice(device.id)"
        >
          <span class="min-w-0 truncate">
            {{ device.name }}
            <span v-if="device.is_default" class="text-[10px] text-ink-2"> (Default)</span>
          </span>
          <AppIcon
            v-if="selectedDeviceId === device.id"
            :name="ICONS.status.check"
            size="xs"
            class="shrink-0"
          />
        </button>
      </div>

      <p
        v-if="!isLoadingOutputDevices && devices.length === 0"
        class="px-2 py-2 text-[11px] text-ink-2 text-center"
        role="status"
      >
        No audio output devices detected.
      </p>

      <p
        v-if="isSwitchingOutputDevice"
        role="status"
        aria-live="polite"
        :data-testid="`${testIdPrefix}-switching`"
        class="px-2 py-1 rounded-lg bg-elevated text-[11px] text-ink-2 flex items-center gap-2"
      >
        <span
          class="block h-3 w-3 border-2 border-current border-t-transparent rounded-full animate-spin shrink-0"
          aria-hidden="true"
        ></span>
        <span>Switching output device…</span>
      </p>

      <p
        v-if="fallbackReason"
        role="status"
        aria-live="polite"
        :data-testid="`${testIdPrefix}-fallback`"
        class="p-2 rounded-lg bg-warn/10 border border-warn/30 text-[11px] text-ink"
      >
        {{ fallbackReason }}
      </p>

      <p
        v-if="outputDeviceError"
        role="alert"
        :data-testid="`${testIdPrefix}-error`"
        class="p-2 rounded-lg bg-error/10 border border-error/30 text-[11px] text-error"
      >
        {{ outputDeviceError }}
      </p>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useAudioOutputDevices } from '@/composables/useAudioOutputDevices'
import { useMenuButton } from '@/composables/useMenuButton'
import { AppIcon } from '@/components/ui'
import { ICONS } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    variant?: 'sidebar' | 'fullscreen' | 'statusbar'
    testIdPrefix?: string
  }>(),
  {
    variant: 'sidebar',
    testIdPrefix: 'output-device',
  },
)
const emit = defineEmits<{ (e: 'open-change', open: boolean): void }>()

const rootRef = ref<HTMLElement | null>(null)
const popoverStyle = ref<Record<string, string>>({})

const {
  isOpen,
  triggerRef,
  menuRef,
  triggerAttrs,
  menuAttrs,
  close,
  toggle,
  onTriggerKeydown,
  onMenuKeydown,
} = useMenuButton({
  idPrefix: 'audio-output-popover',
  rootRef,
  onOpen: () => refreshDevices(),
})

const {
  devices,
  selectedDeviceId,
  usingDefault,
  fallbackReason,
  disconnectedSavedDevice,
  activeOutputLabel,
  isLoadingOutputDevices,
  isSwitchingOutputDevice,
  outputDeviceError,
  refreshAudioOutputDevices,
  setAudioOutputDevice,
} = useAudioOutputDevices()

const defaultDeviceName = computed(() => devices.value.find((d) => d.is_default)?.name ?? null)

const triggerLabel = computed(() => `Audio output: ${activeOutputLabel.value}`)

const triggerClasses = computed(() => {
  if (props.variant === 'fullscreen') {
    return [
      'relative btn btn--ghost btn--icon target-min rounded-full',
      isOpen.value ? 'bg-accent-soft text-accent-ink' : '',
    ]
  }
  if (props.variant === 'statusbar') {
    return [
      'relative icon-btn-target status-bar-btn target-min w-8 h-8 rounded-md inline-flex items-center justify-center transition-colors shrink-0',
      isOpen.value
        ? 'bg-accent-soft text-accent-ink border border-accent/40'
        : 'text-ink-2 hover:bg-elevated hover:text-ink',
    ]
  }
  return [
    'relative w-8 h-8 rounded-md flex items-center justify-center transition-colors',
    isOpen.value
      ? 'bg-accent-soft text-accent-ink'
      : 'text-ink-2 hover:bg-elevated hover:text-ink',
  ]
})

const popoverClasses = computed(() => {
  if (props.variant === 'sidebar') return 'left-0 z-[60]'
  if (props.variant === 'statusbar') return 'right-0 z-[160]'
  return 'right-0 z-[60]'
})

function updatePopoverPosition() {
  if (props.variant !== 'statusbar' || !isOpen.value || typeof window === 'undefined') {
    popoverStyle.value = {}
    return
  }
  const host = rootRef.value
  if (!host) {
    popoverStyle.value = {}
    return
  }
  const rect = host.getBoundingClientRect()
  // In jsdom, layout rects are zeroed; fall back to CSS right-0 alignment.
  if (rect.width === 0 && rect.left === 0 && rect.right === 0) {
    popoverStyle.value = {}
    return
  }
  const viewportWidth = window.innerWidth
  const margin = 8
  const panelWidth = Math.min(256, Math.max(0, viewportWidth - margin * 2))
  const preferredLeft = rect.right - panelWidth
  if (preferredLeft < margin) {
    popoverStyle.value = { left: `${margin - rect.left}px`, right: 'auto' }
    return
  }
  if (rect.right > viewportWidth - margin) {
    popoverStyle.value = { right: `${rect.right - (viewportWidth - margin)}px`, left: 'auto' }
    return
  }
  popoverStyle.value = {}
}

function refreshDevices() {
  void refreshAudioOutputDevices().catch(() => {
    // Error is already surfaced via outputDeviceError.
  })
}

async function selectDevice(deviceId: string | null) {
  try {
    const updated = await setAudioOutputDevice(deviceId)
    if (!updated?.fallback_reason) {
      close({ restoreFocus: true })
    }
  } catch {
    // Keep popover open so the user sees outputDeviceError.
  }
}

watch(isOpen, (open) => {
  emit('open-change', open)
  if (open) {
    updatePopoverPosition()
    window.addEventListener('resize', updatePopoverPosition)
  } else {
    popoverStyle.value = {}
    window.removeEventListener('resize', updatePopoverPosition)
  }
})

onUnmounted(() => {
  window.removeEventListener('resize', updatePopoverPosition)
})
</script>
