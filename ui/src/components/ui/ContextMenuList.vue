<template>
  <ul ref="listEl" class="ctx-menu__list">
    <li
      v-for="it in items"
      :key="it.id"
      :class="['ctx-menu__li relative', it.children?.length ? 'ctx-menu__li--parent' : '']"
      @mouseenter="it.children?.length ? (openId = it.id) : (openId = null)"
      @mouseleave="openId === it.id ? (openId = null) : undefined"
    >
      <div v-if="it.separatorBefore" class="h-px bg-line my-1" aria-hidden="true"></div>
      <button
        type="button"
        role="menuitem"
        :aria-haspopup="it.children?.length ? 'menu' : undefined"
        :aria-expanded="it.children?.length ? openId === it.id : undefined"
        :disabled="it.disabled || (!it.run && !it.children?.length)"
        :title="it.title"
        :data-testid="`${testidPrefix}-${it.id}`"
        :data-menu-id="it.id"
        :class="['ctx-menu__item w-full px-4 py-2 flex items-center gap-3 text-xs transition-colors target-min cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed', it.danger ? 'text-error hover:bg-error/10' : 'text-ink hover:bg-accent-soft']"
        @click="onItemClick(it)"
        @keydown="onItemKeydown($event, it)"
      >
        <span
          v-if="it.icon"
          :class="['material-symbols-outlined text-[16px]', it.iconFilled ? 'material-symbols-filled text-heart' : 'text-ink-3']"
          aria-hidden="true"
        >{{ it.icon }}</span>
        <span class="flex-1 text-left truncate">{{ it.label }}</span>
        <span v-if="it.shortcut" class="text-[10px] text-ink-3 font-mono" aria-hidden="true">{{ it.shortcut }}</span>
        <span v-if="it.children?.length" class="material-symbols-outlined text-[14px] text-ink-3" aria-hidden="true">chevron_right</span>
      </button>
      <!-- X-18: cada submenú se abre por su propio estado (pasar el ratón,
           clic, flecha derecha o Enter), no por el hover de cualquier padre. -->
      <div
        v-if="it.children?.length"
        :class="[
          'absolute w-56 max-h-72 overflow-y-auto bg-elevated border border-line rounded-xl shadow-2xl py-1 transition-all z-50',
          openId === it.id ? 'opacity-100 visible' : 'opacity-0 invisible',
          flipLeft ? 'right-full mr-1' : 'left-full ml-1',
          flipUp ? 'bottom-0' : 'top-0',
        ]"
        role="menu"
        :data-submenu-of="it.id"
      >
        <ContextMenuList
          :items="it.children"
          :testid-prefix="testidPrefix"
          :flip-left="flipLeft"
          :flip-up="flipUp"
          @run="emit('run', $event)"
          @close-submenu="closeAndFocus(it.id)"
        />
      </div>
    </li>
  </ul>
</template>

<script setup lang="ts">
import { nextTick, ref } from 'vue'
import type { MenuItem } from '@/actions/contextMenu'

defineOptions({ name: 'ContextMenuList' })

defineProps<{
  items: MenuItem[]
  testidPrefix: string
  flipLeft: boolean
  flipUp: boolean
}>()

const emit = defineEmits<{
  (e: 'run', item: MenuItem): void
  (e: 'close-submenu'): void
}>()

const listEl = ref<HTMLElement | null>(null)
const openId = ref<string | null>(null)

async function openAndFocus(id: string) {
  openId.value = id
  await nextTick()
  listEl.value
    ?.querySelector<HTMLElement>(`[data-submenu-of="${id}"] [role="menuitem"]:not(:disabled)`)
    ?.focus()
}

function closeAndFocus(id: string) {
  openId.value = null
  listEl.value?.querySelector<HTMLElement>(`[data-menu-id="${id}"]`)?.focus()
}

function onItemClick(it: MenuItem) {
  if (it.children?.length) {
    if (openId.value === it.id) openId.value = null
    else void openAndFocus(it.id)
    return
  }
  if (it.run) emit('run', it)
}

function onItemKeydown(event: KeyboardEvent, it: MenuItem) {
  if (it.children?.length && (event.key === 'ArrowRight' || event.key === 'Enter' || event.key === ' ')) {
    event.preventDefault()
    event.stopPropagation()
    void openAndFocus(it.id)
    return
  }
  if (event.key === 'ArrowLeft') {
    event.preventDefault()
    event.stopPropagation()
    emit('close-submenu')
    return
  }
  // Flechas arriba/abajo y Home/End dentro del menú o submenú: se mueven entre sus hermanos.
  if (
    event.key === 'ArrowDown' ||
    event.key === 'ArrowUp' ||
    event.key === 'Home' ||
    event.key === 'End'
  ) {
    const siblings = Array.from(
      listEl.value?.querySelectorAll<HTMLElement>(':scope > li > [role="menuitem"]:not(:disabled)') ?? [],
    )
    const i = siblings.indexOf(event.currentTarget as HTMLElement)
    if (i < 0 || siblings.length === 0) return
    event.preventDefault()
    event.stopPropagation()
    if (event.key === 'Home') {
      siblings[0].focus()
      return
    }
    if (event.key === 'End') {
      siblings[siblings.length - 1].focus()
      return
    }
    const next = event.key === 'ArrowDown' ? (i + 1) % siblings.length : (i - 1 + siblings.length) % siblings.length
    siblings[next].focus()
  }
}
</script>
