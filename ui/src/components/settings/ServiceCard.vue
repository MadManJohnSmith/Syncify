<template>
  <!-- Compacta (#790): servicio sin conectar ni cuentas. Una sola línea: icono,
       nombre, estado y «Connect». -->
  <div
    v-if="compact"
    class="service-card service-card--compact flex items-center gap-3 rounded-xl border border-line bg-surface px-3 py-2.5 transition-colors hover:border-accent/50"
    :data-testid="`service-card-${currentServiceId}`"
  >
    <div class="h-9 w-9 shrink-0 flex items-center justify-center rounded-lg" :class="providerIconClass">
      <ServiceLogo v-if="logoKey" :service="logoKey" size="md" />
      <span v-else :class="isIconText ? 'font-extrabold text-base italic' : 'material-symbols-outlined text-[20px]'" aria-hidden="true">{{ icon }}</span>
    </div>
    <div class="min-w-0 flex-1">
      <h4 class="truncate text-sm font-medium text-ink">{{ name }}</h4>
      <span class="text-[10px] font-medium text-ink-2">Not Connected</span>
    </div>
    <button
      type="button"
      @click="onConnect"
      data-testid="service-card-connect"
      class="shrink-0 min-h-8 whitespace-nowrap rounded px-3 py-1 text-xs bg-accent-soft text-accent hover:bg-accent hover:text-on-accent transition-colors"
    >
      Connect
    </button>
  </div>

  <!-- Completa: una tarjeta por servicio con todo lo suyo dentro (#790). -->
  <div
    v-else
    class="service-card relative flex h-full flex-col rounded-xl border border-line bg-surface p-4 transition-colors hover:border-accent/50"
    :data-testid="`service-card-${currentServiceId}`"
  >
    <div class="flex items-center gap-3 mb-3">
      <div class="h-10 w-10 shrink-0 flex items-center justify-center rounded-lg" :class="providerIconClass">
        <ServiceLogo v-if="logoKey" :service="logoKey" size="lg" />
        <span v-else :class="isIconText ? 'font-extrabold text-lg italic' : 'material-symbols-outlined text-[24px]'" aria-hidden="true">{{ icon }}</span>
      </div>
      <div class="min-w-0 flex-1">
        <h4 class="truncate font-medium text-ink">{{ name }}</h4>
        <div v-if="isConnected" class="flex items-center gap-2 mt-0.5" data-testid="service-card-status">
          <span class="inline-flex h-2 w-2 shrink-0 rounded-full" :class="statusType === 'success' ? 'bg-ok' : statusType === 'error' ? 'bg-error' : 'bg-warn'"></span>
          <span class="truncate text-[10px] font-medium text-ink-2">{{ status || 'Connected' }}</span>
        </div>
        <span v-else class="text-[10px] font-medium text-ink-2" data-testid="service-card-status">Not Connected</span>
      </div>
    </div>

    <div v-if="isConnected || hasAccount" class="mb-3 flex flex-wrap gap-x-4 gap-y-2">
      <label
        class="flex items-center gap-2 text-xs text-ink-2"
        :class="downloadSupported && !downloadLocked ? 'cursor-pointer' : 'cursor-not-allowed'"
        :title="!downloadSupported ? 'This service does not offer downloads' : downloadLocked ? 'Download settings are not loaded' : 'Turns downloads from this service on or off. The account stays signed in and keeps syncing.'"
      >
        <input
          type="checkbox"
          :checked="downloadSupported && enabled"
          :indeterminate="downloadSupported && downloadLocked"
          :disabled="!downloadSupported || downloadLocked"
          @change="onEnabledChange"
          data-testid="service-card-enabled"
          class="rounded accent-accent focus:ring-accent bg-elevated border-transparent cursor-pointer"
        >
        Enable for downloads
      </label>
      <label
        class="flex items-center gap-2 text-xs text-ink-2 cursor-pointer"
        title="Import this service's favorites and playlists as soon as you connect an account"
      >
        <input
          type="checkbox"
          :checked="autoImport"
          @change="onAutoImportChange"
          data-testid="service-card-auto-import"
          class="rounded accent-accent focus:ring-accent bg-elevated border-transparent cursor-pointer"
        >
        Auto-import library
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
          class="min-h-8 whitespace-nowrap py-1 px-3 bg-elevated rounded hover:bg-highest transition-colors text-ink-2"
        >
          Re-authenticate
        </button>
        <button
          v-else
          type="button"
          @click="onConnect"
          data-testid="service-card-connect"
          class="min-h-8 whitespace-nowrap py-1 px-3 bg-accent-soft text-accent rounded hover:bg-accent hover:text-on-accent transition-colors"
        >
          Connect
        </button>
        <button
          v-if="isConnected"
          type="button"
          @click="onDisconnect"
          data-testid="service-card-disconnect"
          class="min-h-8 whitespace-nowrap py-1 px-3 text-error hover:bg-error/10 rounded transition-colors"
        >
          Disconnect
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import ServiceLogo from '@/components/ui/ServiceLogo.vue'
import { resolveServiceLogo } from '@/utils/serviceLogos'

export interface ServiceCardProps {
  id?: string | number
  serviceId?: string
  name: string
  icon: string
  color?: string
  isConnected: boolean
  hasAccount?: boolean
  user?: string
  status?: string
  statusType?: 'success' | 'warning' | 'error'
  isIconText?: boolean
  enabled?: boolean
  /** `services.supports_download`: sin descargas, el interruptor no se puede tocar. */
  downloadSupported?: boolean
  /** La lista de servicios apagados no está cargada: no se puede escribir. */
  downloadLocked?: boolean
  autoImport?: boolean
  /** Servicio sin conectar ni cuentas: tarjeta de una línea (sección «Available»). */
  compact?: boolean
}

const props = withDefaults(defineProps<ServiceCardProps>(), {
  id: undefined,
  serviceId: undefined,
  color: undefined,
  user: undefined,
  hasAccount: false,
  status: undefined,
  statusType: 'success',
  isIconText: false,
  enabled: true,
  downloadSupported: true,
  downloadLocked: false,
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

/** Id or name that resolves to a bundled official logo, or null. */
const logoKey = computed<string | null>(() => {
  if (resolveServiceLogo(currentServiceId.value)) return currentServiceId.value
  if (resolveServiceLogo(props.name)) return props.name
  return null
})

const PROVIDER_ICON_CLASSES: Record<string, string> = {
  spotify: 'bg-provider-spotify/10 text-provider-spotify',
  apple: 'bg-provider-apple/10 text-provider-apple',
  apple_music: 'bg-provider-apple/10 text-provider-apple',
  qobuz: 'bg-provider-qobuz/10 text-provider-qobuz',
  tidal: 'bg-provider-tidal/10 text-provider-tidal',
  deezer: 'bg-provider-deezer/10 text-provider-deezer',
  soundcloud: 'bg-provider-soundcloud/10 text-provider-soundcloud',
  musix: 'bg-provider-musixmatch/10 text-provider-musixmatch',
  musixmatch: 'bg-provider-musixmatch/10 text-provider-musixmatch',
}

const providerIconClass = computed<string>(() => {
  const byId = currentServiceId.value.toLowerCase().replace(/[\s-]+/g, '_')
  const byName = props.name.toLowerCase().replace(/[\s-]+/g, '_')
  return PROVIDER_ICON_CLASSES[byId] ?? PROVIDER_ICON_CLASSES[byName] ?? 'bg-elevated text-ink-2'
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
