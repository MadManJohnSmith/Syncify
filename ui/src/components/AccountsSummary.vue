<script setup lang="ts">
/**
 * #748: las cuentas de una fila en una sola línea. Con varias, «N accounts» y el
 * detalle en un tooltip propio, fuera de la lista virtual para que no lo recorte.
 */
import { computed, ref } from 'vue'

const props = defineProps<{
  accounts: Array<{ accountId: number; displayName?: string | null; serviceName: string }>
}>()

const anchor = ref<HTMLElement | null>(null)
const position = ref<{ top: string; left: string } | null>(null)

const lines = computed(() =>
  props.accounts.map(a => ({ id: a.accountId, text: `${a.displayName || 'Unknown account'} · ${a.serviceName}` }))
)
const summary = computed(() =>
  props.accounts.length === 1
    ? props.accounts[0]!.displayName || 'Unknown account'
    : `${props.accounts.length} accounts`
)

function show() {
  const rect = anchor.value?.getBoundingClientRect()
  if (rect) position.value = { top: `${rect.bottom + 4}px`, left: `${rect.left}px` }
}

function hide() {
  position.value = null
}
</script>

<template>
  <span
    v-if="accounts.length"
    ref="anchor"
    tabindex="0"
    class="min-w-0 max-w-full truncate px-2 py-0.5 rounded bg-accent-tint text-accent-ink text-xs font-semibold target-min inline-flex items-center"
    data-testid="accounts-summary"
    :aria-label="lines.map(l => l.text).join(', ')"
    @mouseenter="show"
    @mouseleave="hide"
    @focus="show"
    @blur="hide"
  >{{ summary }}</span>
  <Teleport to="body">
    <div
      v-if="position"
      role="tooltip"
      class="fixed z-50 max-w-xs p-2 text-xs text-ink bg-elevated border border-line rounded-lg shadow-xl pointer-events-none"
      :style="position"
    >
      <p v-for="line in lines" :key="line.id" class="truncate">{{ line.text }}</p>
    </div>
  </Teleport>
</template>
