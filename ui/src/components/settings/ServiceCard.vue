<template>
  <!-- Compacta (#790): servicio sin conectar ni cuentas. Una sola línea: icono,
       nombre, estado y «Connect». -->
  <div
    v-if="compact"
    class="service-card service-card--compact flex items-center gap-3 rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark px-3 py-2.5 transition-colors hover:border-primary/50"
    :data-testid="`service-card-${currentServiceId}`"
  >
    <div class="h-9 w-9 shrink-0 flex items-center justify-center rounded-lg" :style="{ backgroundColor: color + '1A', color: color }">
      <span :class="isIconText ? 'font-extrabold text-base italic' : 'material-symbols-outlined text-[20px]'" aria-hidden="true">{{ icon }}</span>
    </div>
    <div class="min-w-0 flex-1">
      <h4 class="truncate text-sm font-medium text-gray-900 dark:text-white">{{ name }}</h4>
      <span class="text-[10px] font-medium text-text-secondary">Not Connected</span>
    </div>
    <button
      type="button"
      @click="onConnect"
      data-testid="service-card-connect"
      class="shrink-0 whitespace-nowrap rounded px-3 py-1.5 text-xs bg-primary/10 text-primary hover:bg-primary hover:text-white transition-colors"
    >
      Connect
    </button>
  </div>

  <!-- Completa: una tarjeta por servicio con todo lo suyo dentro (#790). -->
  <div
    v-else
    class="service-card relative flex h-full flex-col rounded-xl border border-gray-200 dark:border-border-dark bg-white dark:bg-surface-dark p-4 transition-colors hover:border-primary/50"
    :data-testid="`service-card-${currentServiceId}`"
  >
    <div class="flex items-center gap-3 mb-3">
      <div class="h-10 w-10 shrink-0 flex items-center justify-center rounded-lg" :style="{ backgroundColor: color + '1A', color: color }">
        <span :class="isIconText ? 'font-extrabold text-lg italic' : 'material-symbols-outlined text-[24px]'" aria-hidden="true">{{ icon }}</span>
      </div>
      <div class="min-w-0 flex-1">
        <h4 class="truncate font-medium text-gray-900 dark:text-white">{{ name }}</h4>
        <div v-if="isConnected" class="flex items-center gap-1.5 mt-0.5" data-testid="service-card-status">
          <span class="inline-flex h-2 w-2 shrink-0 rounded-full" :class="statusType === 'success' ? 'bg-success' : statusType === 'error' ? 'bg-error' : 'bg-warning'"></span>
          <span class="truncate text-[10px] font-medium text-text-secondary">{{ status || 'Connected' }}</span>
        </div>
        <span v-else class="text-[10px] font-medium text-text-secondary" data-testid="service-card-status">Not Connected</span>
      </div>
    </div>

    <div v-if="isConnected || hasAccount" class="mb-3 flex flex-wrap gap-x-4 gap-y-1.5">
      <label class="flex items-center gap-2 text-xs text-gray-700 dark:text-gray-300 cursor-pointer">
        <input
          type="checkbox"
          :checked="enabled"
          @change="onEnabledChange"
          data-testid="service-card-enabled"
          class="rounded text-primary focus:ring-primary bg-gray-100 dark:bg-surface-highlight border-transparent cursor-pointer"
        >
        Enable for downloads
      </label>
      <label
        class="flex items-center gap-2 text-xs text-gray-700 dark:text-gray-300 cursor-pointer"
        title="Import this service's favorite tracks as soon as you connect an account"
      >
        <input
          type="checkbox"
          :checked="autoImport"
          @change="onAutoImportChange"
          data-testid="service-card-auto-import"
          class="rounded text-primary focus:ring-primary bg-gray-100 dark:bg-surface-highlight border-transparent cursor-pointer"
        >
        Auto-import favorites
      </label>
    </div>

    <!-- Cuentas, cuenta preferida y login en curso: dentro de la tarjeta. -->
    <slot name="accounts" />
    <slot name="preferred" />
    <slot name="login" />

    <div class="mt-auto pt-3 space-y-2">
      <slot name="footer" />
      <div class="grid gap-2 text-xs" :class="isConnected ? 'grid-cols-2' : 'grid-cols-1'">
        <button
          v-if="isConnected"
          type="button"
          @click="onReauth"
          data-testid="service-card-reauth"
          class="whitespace-nowrap py-1.5 px-3 bg-gray-100 dark:bg-surface-highlight rounded hover:bg-gray-200 dark:hover:bg-white/10 transition-colors text-gray-700 dark:text-gray-300"
        >
          Re-authenticate
        </button>
        <button
          v-else
          type="button"
          @click="onConnect"
          data-testid="service-card-connect"
          class="whitespace-nowrap py-1.5 px-3 bg-primary/10 text-primary rounded hover:bg-primary hover:text-white transition-colors"
        >
          Connect
        </button>
        <button
          v-if="isConnected"
          type="button"
          @click="onDisconnect"
          data-testid="service-card-disconnect"
          class="whitespace-nowrap py-1.5 px-3 text-error hover:bg-error/10 rounded transition-colors"
        >
          Disconnect
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'

export interface ServiceCardProps {
  id?: string | number
  serviceId?: string
  name: string
  icon: string
  color: string
  isConnected: boolean
  hasAccount?: boolean
  user?: string
  status?: string
  statusType?: 'success' | 'warning' | 'error'
  isIconText?: boolean
  enabled?: boolean
  autoImport?: boolean
  /** Servicio sin conectar ni cuentas: tarjeta de una línea (sección «Available»). */
  compact?: boolean
}

const props = withDefaults(defineProps<ServiceCardProps>(), {
  id: undefined,
  serviceId: undefined,
  user: undefined,
  hasAccount: false,
  status: undefined,
  statusType: 'success',
  isIconText: false,
  enabled: true,
  autoImport: true,
  compact: false,
})

const emit = defineEmits<{
  (e: 'connect', serviceId: string): void;
  (e: 'disconnect', serviceId: string): void;
  (e: 'reauth', serviceId: string): void;
  (e: 'update:enabled', value: boolean): void;
  (e: 'update:autoImport', value: boolean): void;
  (e: 'toggleEnabled', serviceId: string, value: boolean): void;
  (e: 'toggleAutoImport', serviceId: string, value: boolean): void;
}>()

const currentServiceId = computed<string>(() => {
  if (props.serviceId !== undefined && props.serviceId !== '') {
    return String(props.serviceId)
  }
  if (props.id !== undefined && props.id !== '') {
    return String(props.id)
  }
  return props.name.toLowerCase()
})

function onConnect() {
  emit('connect', currentServiceId.value)
}

function onDisconnect() {
  emit('disconnect', currentServiceId.value)
}

function onReauth() {
  emit('reauth', currentServiceId.value)
}

function onEnabledChange(event: Event) {
  const target = event.target as HTMLInputElement
  const isChecked = target ? target.checked : false
  emit('update:enabled', isChecked)
  emit('toggleEnabled', currentServiceId.value, isChecked)
}

function onAutoImportChange(event: Event) {
  const target = event.target as HTMLInputElement
  const isChecked = target ? target.checked : false
  emit('update:autoImport', isChecked)
  emit('toggleAutoImport', currentServiceId.value, isChecked)
}
</script>
