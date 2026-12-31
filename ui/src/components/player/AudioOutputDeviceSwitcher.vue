<template>
  <div
    ref="rootRef"
    class="relative inline-flex items-center"
    @keydown.esc="onEscape"
  >
    <button
      ref="triggerRef"
      type="button"
      :class="triggerClasses"
      :title="triggerLabel"
      :aria-label="triggerLabel"
      aria-haspopup="menu"
      :aria-expanded="isOpen"
      :aria-controls="popoverId"
      :data-testid="`${testIdPrefix}-trigger`"
      @click="togglePopover"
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
        :data-testid="`${testIdPrefix}-status-fallback`"
        class="output-status-badge output-status-badge--warn"
        aria-hidden="true"
      >
        <AppIcon :name="ICONS.status.warning" size="xs" class="output-status-badge__icon" />
      </span>
      <span
        v-else-if="!usingDefault"
        :data-testid="`${testIdPrefix}-status-custom`"
        class="output-status-badge output-status-badge--custom"
        aria-hidden="true"
      >
        <AppIcon :name="ICONS.status.check" size="xs" class="output-status-badge__icon" />
      </span>
    </button>

    <div
      v-if="isOpen"
      :id="popoverId"
      ref="popoverRef"
      role="menu"
      aria-label="Audio output device"
      :data-testid="`${testIdPrefix}-popover`"
      class="absolute bottom-[calc(100%+8px)] w-64 max-w-[calc(100vw-1rem)] rounded-xl border border-line bg-surface shadow-lg p-2 space-y-2"
      :class="popoverClasses"
      :style="popoverStyle"
      @keydown.down.prevent="moveFocus(1)"
      @keydown.up.prevent="moveFocus(-1)"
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

      <div class="max-h-56 overflow-y-auto space-y-0.5">
        <button
          type="button"
          role="menuitemradio"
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

        <p
          v-if="!isLoadingOutputDevices && devices.length === 0"
          class="px-2 py-2 text-[11px] text-ink-2 text-center"
          role="status"
        >
          No audio output devices detected.
        </p>
      </div>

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
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useAudioOutputDevices } from '@/composables/useAudioOutputDevices'
import { AppIcon } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { nextFormId } from '@/utils/formId'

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

const popoverId = nextFormId('audio-output-popover')
const rootRef = ref<HTMLElement | null>(null)
const triggerRef = ref<HTMLButtonElement | null>(null)
const popoverRef = ref<HTMLElement | null>(null)
const isOpen = ref(false)
const popoverStyle = ref<Record<string, string>>({})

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

const triggerLabel = computed(() => {
  const base = `Audio output: ${activeOutputLabel.value}`
  if (fallbackReason.value) return `${base} (fallback active)`
  if (!usingDefault.value) return `${base} (custom device)`
  return base
})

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

function togglePopover() {
  if (isOpen.value) {
    closePopover(false)
  } else {
    isOpen.value = true
    refreshDevices()
  }
}

function closePopover(returnFocus: boolean) {
  if (!isOpen.value) return
  isOpen.value = false
  if (returnFocus) {
    void nextTick(() => {
      triggerRef.value?.focus()
    })
  }
}

function onEscape(event: KeyboardEvent) {
  if (!isOpen.value) return
  event.stopPropagation()
  event.preventDefault()
  closePopover(true)
}

function moveFocus(delta: 1 | -1) {
  const container = popoverRef.value
  if (!container) return
  const items = Array.from(
    container.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]:not(:disabled)'),
  )
  if (items.length === 0) return
  const activeIndex = items.findIndex((el) => el === document.activeElement)
  const nextIndex =
    activeIndex === -1
      ? delta > 0
        ? 0
        : items.length - 1
      : (activeIndex + delta + items.length) % items.length
  items[nextIndex]?.focus()
}

async function selectDevice(deviceId: string | null) {
  try {
    const updated = await setAudioOutputDevice(deviceId)
    if (!updated?.fallback_reason) {
      closePopover(true)
    }
  } catch {
    // Keep popover open so the user sees outputDeviceError.
  }
}

function onOutsidePointerDown(event: PointerEvent) {
  const target = event.target as Node | null
  if (!target || !rootRef.value) return
  if (!rootRef.value.contains(target)) {
    closePopover(false)
  }
}

watch(isOpen, (open) => {
  emit('open-change', open)
  if (open) {
    updatePopoverPosition()
    document.addEventListener('pointerdown', onOutsidePointerDown)
    window.addEventListener('resize', updatePopoverPosition)
  } else {
    popoverStyle.value = {}
    document.removeEventListener('pointerdown', onOutsidePointerDown)
    window.removeEventListener('resize', updatePopoverPosition)
  }
})

onUnmounted(() => {
  document.removeEventListener('pointerdown', onOutsidePointerDown)
  window.removeEventListener('resize', updatePopoverPosition)
})
</script>

<style scoped>
.output-status-badge {
  position: absolute;
  top: 1px;
  right: 1px;
  width: 12px;
  height: 12px;
  border-radius: 9999px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: var(--surface);
  pointer-events: none;
}
.output-status-badge--warn {
  color: var(--warn);
}
.output-status-badge--custom {
  color: var(--accent-ink);
}
.output-status-badge__icon {
  font-size: 11px !important;
}
@media (forced-colors: active) {
  .output-status-badge {
    border: 1px solid CanvasText;
    background: Canvas;
    color: CanvasText;
  }
}
</style>
