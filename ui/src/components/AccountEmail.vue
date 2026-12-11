<script setup lang="ts">
/**
 * #750: correo enmascarado que un clic muestra completo y otro oculta. La
 * dirección completa se pide al revelar y vive solo en este componente (el
 * estado compartido sigue enmascarado, ADR-0007 decisión 7).
 */
import { ref, watch, onDeactivated } from 'vue'
import { accountsApi } from '@/api/accounts'

const props = defineProps<{
  /** Lo que la ficha muestra: el correo enmascarado o un nombre. */
  text: string
  account?: { id?: number | null; email?: string | null } | null
}>()

const full = ref<string | null>(null)

function hide() {
  full.value = null
}

async function toggle() {
  if (full.value !== null) return hide()
  const id = props.account?.id
  if (id == null) return
  const email = await accountsApi.revealAccountEmail(id).catch(() => null)
  if (props.account?.id === id) full.value = email
}

watch(() => [props.account?.id, props.text], hide)
onDeactivated(hide)
</script>

<template>
  <button
    v-if="account?.email && text === account.email"
    type="button"
    class="select-text cursor-pointer max-w-full truncate align-bottom text-left hover:text-primary"
    data-testid="account-email"
    :aria-pressed="full !== null"
    :title="full === null ? 'Show full email' : 'Hide email'"
    @click.stop="toggle"
  >{{ full ?? text }}</button>
  <template v-else>{{ text }}</template>
</template>
