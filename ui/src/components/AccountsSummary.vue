<script setup lang="ts">
/** #748: las cuentas de una fila en una sola línea. Con varias, «N accounts». */
import { computed } from 'vue'
import ListSummary from '@/components/ListSummary.vue'

const props = defineProps<{
  accounts: Array<{ accountId: number; displayName?: string | null; serviceName: string }>
}>()

const lines = computed(() =>
  props.accounts.map(a => ({ id: a.accountId, text: `${a.displayName || 'Unknown account'} · ${a.serviceName}` }))
)
const summary = computed(() =>
  props.accounts.length === 1
    ? props.accounts[0]!.displayName || 'Unknown account'
    : `${props.accounts.length} accounts`
)
</script>

<template>
  <ListSummary :lines="lines" :summary="summary" testid="accounts-summary" />
</template>
