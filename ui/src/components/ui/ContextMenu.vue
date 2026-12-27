<template>
  <Teleport to="body">
    <div
      v-if="open"
      ref="root"
      class="ctx-menu context-menu fixed z-[240] w-56 bg-elevated border border-line rounded-xl shadow-2xl py-1"
      :style="{ left: `${pos.x}px`, top: `${pos.y}px` }"
      role="menu"
      :data-testid="`${testidPrefix}-menu`"
      @click.stop
      @contextmenu.prevent
      @keydown="onKeydown"
    >
      <ContextMenuList :items="items" :testid-prefix="testidPrefix" :flip-left="flipLeft" :flip-up="flipUp" @run="runItem" />
    </div>
  </Teleport>
</template>

<script setup lang="ts">
/**
 * Menú contextual compartido (#49). Recibe los elementos ya decididos por
 * `actions/contextMenu.ts` y se encarga de pintarlos: posición dentro de la
 * ventana, submenús que se abren hacia donde hay sitio, Esc y clic fuera.
 */
import { nextTick, onBeforeUnmount, ref, watch } from 'vue'
import type { MenuItem } from '@/actions/contextMenu'
import { useEscapeLayer } from '@/composables/useEscapeLayer'
import ContextMenuList from './ContextMenuList.vue'

const props = withDefaults(defineProps<{
  open: boolean
  x: number
  y: number
  items: MenuItem[]
  testidPrefix?: string
}>(), { testidPrefix: 'context' })

const emit = defineEmits<{ (e: 'close'): void }>()

const root = ref<HTMLElement | null>(null)
const pos = ref({ x: 0, y: 0 })
const flipLeft = ref(false)
const flipUp = ref(false)
const PAD = 8

function place() {
  const vw = window.innerWidth || 1200
  const vh = window.innerHeight || 800
  const w = root.value?.offsetWidth || 224
  const h = root.value?.offsetHeight || 360
  pos.value = {
    x: Math.max(PAD, Math.min(props.x, vw - w - PAD)),
    y: Math.max(PAD, Math.min(props.y, vh - h - PAD)),
  }
  // Los submenús miden lo mismo que el menú: si no caben a la derecha o
  // abajo, se abren hacia el otro lado.
  flipLeft.value = pos.value.x + w * 2 + PAD > vw
  flipUp.value = pos.value.y + h + 200 > vh
}

function onOutside(event: MouseEvent) {
  if (root.value && !root.value.contains(event.target as Node)) emit('close')
}

function onScroll() {
  emit('close')
}

function onDocumentScroll(event: Event) {
  if (root.value && event.target instanceof Node && root.value.contains(event.target)) return
  emit('close')
}

useEscapeLayer(() => props.open, () => emit('close'))

watch(() => [props.open, props.x, props.y] as const, async ([open]) => {
  document.removeEventListener('mousedown', onOutside, true)
  document.removeEventListener('scroll', onDocumentScroll, true)
  window.removeEventListener('blur', onScroll)
  if (!open) return
  pos.value = { x: props.x, y: props.y }
  await nextTick()
  place()
  document.addEventListener('mousedown', onOutside, true)
  document.addEventListener('scroll', onDocumentScroll, true)
  window.addEventListener('blur', onScroll)
  root.value?.querySelector<HTMLElement>('[role="menuitem"]:not(:disabled)')?.focus()
}, { immediate: true })

onBeforeUnmount(() => {
  document.removeEventListener('mousedown', onOutside, true)
  document.removeEventListener('scroll', onDocumentScroll, true)
  window.removeEventListener('blur', onScroll)
})

function runItem(item: MenuItem) {
  emit('close')
  void Promise.resolve().then(() => item.run?.())
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault()
    event.stopPropagation()
    emit('close')
    return
  }
  if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
  event.preventDefault()
  const buttons = Array.from(root.value?.querySelectorAll<HTMLElement>(':scope > ul > li > [role="menuitem"]:not(:disabled)') ?? [])
  if (!buttons.length) return
  const i = buttons.indexOf(document.activeElement as HTMLElement)
  const next = event.key === 'ArrowDown' ? (i + 1) % buttons.length : (i - 1 + buttons.length) % buttons.length
  buttons[next].focus()
}
</script>
