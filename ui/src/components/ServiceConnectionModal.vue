<template>
  <BaseModal
    :open="modelValue"
    title="Add New Service"
    subtitle="Select a streaming service to connect"
    :icon="ICONS.action.add"
    size="lg"
    @close="handleClose"
  >
    <div class="add-connection-wizard grid grid-cols-2 sm:grid-cols-3 gap-3">
      <button
        v-for="service in pickerServices"
        :key="service.id"
        type="button"
        class="choice-card group flex flex-col items-center justify-center p-4 text-center"
        :disabled="disabled"
        :data-testid="`service-picker-option-${service.id}`"
        @click="selectService(service.id)"
      >
        <div
          :class="[
            'h-12 w-12 mx-auto rounded-xl flex items-center justify-center mb-2 transition-transform group-hover:scale-105',
            service.bgClass,
          ]"
        >
          <ServiceLogo
            :service="service.id"
            size="lg"
            :fallback-icon="service.materialIcon"
          />
        </div>
        <p class="font-semibold text-ink text-sm">{{ service.displayName }}</p>
        <p
          v-if="service.connected"
          class="text-xs text-accent mt-1 font-medium"
          :data-testid="`service-picker-status-${service.id}`"
        >
          Add another account
        </p>
        <p
          v-else
          class="text-xs text-ink-2 mt-1"
          :data-testid="`service-picker-status-${service.id}`"
        >
          Connect
        </p>
      </button>
    </div>

    <template #footer>
      <button
        type="button"
        class="btn btn--secondary"
        data-testid="service-picker-cancel"
        @click="handleClose"
      >
        Cancel
      </button>
    </template>
  </BaseModal>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { ICONS } from '@/design/icons'
import {
  formatServiceName,
  getServiceBgClass,
  getServiceMaterialIcon,
  normalizeServiceKey,
  type StreamingServiceId,
} from '@/utils/serviceMetadata'

const PICKER_SERVICE_ORDER: readonly StreamingServiceId[] = [
  'spotify',
  'apple_music',
  'tidal',
  'qobuz',
  'deezer',
  'soundcloud',
]

const props = withDefaults(
  defineProps<{
    modelValue: boolean
    connectedServices?: readonly string[]
    disabled?: boolean
  }>(),
  {
    connectedServices: () => [],
    disabled: false,
  },
)

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'select', serviceId: StreamingServiceId): void
}>()

const connectedSet = computed(() => {
  const normalized = new Set<string>()
  for (const service of props.connectedServices) {
    const key = normalizeServiceKey(service)
    if (key) normalized.add(key)
  }
  return normalized
})

const pickerServices = computed(() =>
  PICKER_SERVICE_ORDER.map((id) => ({
    id,
    displayName: formatServiceName(id),
    bgClass: getServiceBgClass(id),
    materialIcon: getServiceMaterialIcon(id),
    connected: connectedSet.value.has(id),
  })),
)

function handleClose() {
  emit('update:modelValue', false)
}

function selectService(serviceId: StreamingServiceId) {
  if (props.disabled) return
  emit('update:modelValue', false)
  emit('select', serviceId)
}
</script>
