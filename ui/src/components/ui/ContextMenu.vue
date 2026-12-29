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
import { useFocusReturn } from '@/composables/useFocusReturn'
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
const focusReturn = useFocusReturn()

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

function closeMenu(reason: 'restore' | 'skip') {
  if (reason === 'skip') {
    focusReturn.skip()
    emit('close')
    return
  }
  const activeBeforeEmit = document.activeElement
  emit('close')
  const activeAfterEmit = document.activeElement
  const movedOutsideMenu =
    activeAfterEmit !== activeBeforeEmit &&
    activeAfterEmit !== document.body &&
    activeAfterEmit instanceof HTMLElement &&
    (!root.value || !root.value.contains(activeAfterEmit))
  if (movedOutsideMenu) {
    focusReturn.skip()
  } else {
    focusReturn.restore()
  }
}

function onOutside(event: MouseEvent) {
  if (root.value && !root.value.contains(event.target as Node)) closeMenu('skip')
}

function onScroll() {
  closeMenu('skip')
}

function onDocumentScroll(event: Event) {
  if (root.value && event.target instanceof Node && root.value.contains(event.target)) return
  closeMenu('skip')
}

useEscapeLayer(() => props.open, () => closeMenu('restore'))

watch(() => [props.open, props.x, props.y] as const, async ([open], prev) => {
  const wasOpen = prev?.[0] ?? false
  document.removeEventListener('mousedown', onOutside, true)
  document.removeEventListener('scroll', onDocumentScroll, true)
  window.removeEventListener('blur', onScroll)
  if (!open) {
    focusReturn.skip()
    return
  }
  const active = document.activeElement
  if (!wasOpen || !root.value || !root.value.contains(active)) {
    focusReturn.capture()
  }
  pos.value = { x: props.x, y: props.y }
  await nextTick()
  if (!props.open) return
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
  focusReturn.skip()
})

function runItem(item: MenuItem) {
  // Restore focus to the trigger before running the item in a microtask so
  // in-place actions stay anchored on the trigger and any BaseModal opened by
  // `item.run()` captures the original trigger in `useFocusTrap`.
  closeMenu('restore')
  void Promise.resolve().then(() => item.run?.())
}

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' || event.key === 'Tab') {
    event.preventDefault()
    event.stopPropagation()
    closeMenu('restore')
    return
  }
  if (
    event.key !== 'ArrowDown' &&
    event.key !== 'ArrowUp' &&
    event.key !== 'Home' &&
    event.key !== 'End'
  ) {
    return
  }
  event.preventDefault()
  const buttons = Array.from(root.value?.querySelectorAll<HTMLElement>(':scope > ul > li > [role="menuitem"]:not(:disabled)') ?? [])
  if (!buttons.length) return
  if (event.key === 'Home') {
    buttons[0].focus()
    return
  }
  if (event.key === 'End') {
    buttons[buttons.length - 1].focus()
    return
  }
  const i = buttons.indexOf(document.activeElement as HTMLElement)
  const next = event.key === 'ArrowDown'
    ? (i === -1 ? 0 : (i + 1) % buttons.length)
    : (i === -1 ? buttons.length - 1 : (i - 1 + buttons.length) % buttons.length)
  buttons[next].focus()
}
</script>
