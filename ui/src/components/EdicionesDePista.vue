<template>
  <section class="space-y-2" data-testid="ediciones-de-pista">
    <button
      type="button"
      class="flex w-full items-center justify-between gap-3 text-left target-min"
      :aria-expanded="abierto"
      data-testid="ediciones-toggle"
      @click="abierto = !abierto"
    >
      <span class="text-sm font-semibold text-ink">Editions</span>
      <span class="flex items-center gap-2">
        <span class="text-xs text-ink-2" data-testid="ediciones-resumen">
          {{ resumen }}
        </span>
        <AppIcon
          :name="ICONS.nav.expand"
          size="sm"
          class="text-ink-3 transition-transform"
          :class="{ 'rotate-180': abierto }"
        />
      </span>
    </button>

    <div v-if="abierto" class="space-y-2" data-testid="ediciones-lista">
      <p class="text-xs text-ink-2">
        Your library keeps one version of this recording; its album doesn't change.
        <strong>Confirm</strong> marks an edition as checked so it stops counting as
        pending; <strong>Dismiss</strong> forgets it, and it shows up again if the
        service brings it back.
      </p>

      <p v-if="loading" class="text-sm text-ink-2">Loading…</p>
      <p
        v-else-if="error"
        class="select-text text-sm text-error"
        data-testid="ediciones-error"
      >
        {{ error }}
      </p>
      <p
        v-else-if="ediciones.length === 0"
        class="text-sm text-ink-2"
        data-testid="ediciones-vacio"
      >
        No other appearances recorded.
      </p>
      <ul v-else class="divide-y divide-line">
        <li
          v-for="edicion in ediciones"
          :key="`${edicion.service}:${edicion.service_track_id}`"
          class="py-2"
          data-testid="edicion"
          :title="`${edicion.service} · ${edicion.service_track_id}`"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <p class="truncate text-sm text-ink" data-testid="edicion-album">
                {{ edicion.album ?? 'No album data (older appearance)' }}
              </p>
              <p class="text-xs text-ink-2">
                {{ nombreDelServicio(edicion.service) }} ·
                <span :data-testid="`edicion-estado-${edicion.validation_status}`">
                  {{ edicion.validation_status === 'verified' ? 'Checked' : 'To review' }}
                </span>
              </p>
            </div>
            <div class="flex shrink-0 items-center gap-2">
              <button
                v-if="edicion.validation_status !== 'verified'"
                type="button"
                :disabled="resolviendo === edicion.item_id"
                class="btn btn--ghost btn--compact target-min text-xs font-medium text-ok"
                :aria-label="formatActionLabel('Confirm', etiquetaDeEdicion(edicion))"
                data-testid="edicion-confirmar"
                @click="resolver(edicion, true)"
              >
                Confirm
              </button>
              <button
                type="button"
                :disabled="resolviendo === edicion.item_id"
                class="btn btn--ghost btn--compact target-min text-xs font-medium text-ink-2 hover:text-error"
                :aria-label="formatActionLabel('Dismiss', etiquetaDeEdicion(edicion))"
                data-testid="edicion-descartar"
                @click="resolver(edicion, false)"
              >
                Dismiss
              </button>
            </div>
          </div>
        </li>
      </ul>
    </div>
  </section>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import { formatActionLabel } from '@/utils/actionLabel'
import { formatServiceName } from '@/utils/serviceMetadata'
import { computed, ref, watch } from 'vue'
import { AppIcon } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { getEdicionesDePista, resolverAparicion, type EdicionDePista } from '../api/editions'

const props = defineProps<{ trackId: number | null }>()

const ediciones = ref<EdicionDePista[]>([])
const loading = ref(false)
const error = ref<string | null>(null)
const resolviendo = ref<number | null>(null)
const abierto = ref(false)

function nombreDelServicio(service: string): string {
  return formatServiceName(service)
}

function etiquetaDeEdicion(edicion: EdicionDePista): string {
  return `${edicion.album ?? 'older appearance'} (${nombreDelServicio(edicion.service)})`
}

/** Cuenta álbumes, no apariciones: tres ítems del mismo recopilatorio son uno. */
const albumes = computed(() => {
  const vistos = new Set<string>()
  for (const edicion of ediciones.value) {
    vistos.add(edicion.album ?? `${edicion.service}:${edicion.service_track_id}`)
  }
  return vistos.size
})

const pendientes = computed(
  () => ediciones.value.filter((edicion) => edicion.validation_status !== 'verified').length,
)

const resumen = computed(() => {
  // C-35: texto de pantalla en inglés.
  if (loading.value) return 'Loading…'
  if (ediciones.value.length === 0) return 'No other appearances'
  const cuenta = albumes.value === 1 ? '1 album' : `${albumes.value} albums`
  const porRevisar = pendientes.value === 1 ? '1 to review' : `${pendientes.value} to review`
  return `Also on ${cuenta} · ${porRevisar}`
})

async function cargar(trackId: number | null) {
  if (!trackId) {
    ediciones.value = []
    return
  }
  loading.value = true
  error.value = null
  try {
    ediciones.value = await getEdicionesDePista(trackId)
  } catch (e) {
    error.value = formatActionError(e)
    ediciones.value = []
  } finally {
    loading.value = false
  }
}

async function resolver(edicion: EdicionDePista, confirmar: boolean) {
  if (!props.trackId) return
  resolviendo.value = edicion.item_id
  error.value = null
  try {
    await resolverAparicion(edicion.item_id, props.trackId, confirmar)
    await cargar(props.trackId)
  } catch (e) {
    error.value = formatActionError(e)
  } finally {
    resolviendo.value = null
  }
}

watch(() => props.trackId, cargar, { immediate: true })
</script>
