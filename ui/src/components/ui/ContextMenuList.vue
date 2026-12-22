<template>
  <ul class="ctx-menu__list">
    <li
      v-for="it in items"
      :key="it.id"
      :class="['ctx-menu__li relative group', it.children?.length ? 'ctx-menu__li--parent' : '']"
    >
      <div v-if="it.separatorBefore" class="h-px bg-line my-1" aria-hidden="true"></div>
      <button
        type="button"
        role="menuitem"
        :aria-haspopup="it.children?.length ? 'menu' : undefined"
        :disabled="it.disabled || (!it.run && !it.children?.length)"
        :title="it.title"
        :data-testid="`${testidPrefix}-${it.id}`"
        :class="['ctx-menu__item w-full px-4 py-2 flex items-center gap-3 text-xs transition-colors target-min cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed', it.danger ? 'text-error hover:bg-error/10' : 'text-ink hover:bg-accent-soft']"
        @click="it.run ? emit('run', it) : undefined"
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
      <div
        v-if="it.children?.length"
        :class="[
          'absolute w-56 max-h-72 overflow-y-auto bg-elevated border border-line rounded-xl shadow-2xl py-1 opacity-0 invisible group-hover:opacity-100 group-hover:visible group-focus-within:opacity-100 group-focus-within:visible transition-all z-50',
          flipLeft ? 'right-full mr-1' : 'left-full ml-1',
          flipUp ? 'bottom-0' : 'top-0',
        ]"
        role="menu"
      >
        <ContextMenuList :items="it.children" :testid-prefix="testidPrefix" :flip-left="flipLeft" :flip-up="flipUp" @run="emit('run', $event)" />
      </div>
    </li>
  </ul>
</template>

<script setup lang="ts">
import type { MenuItem } from '@/actions/contextMenu'

defineOptions({ name: 'ContextMenuList' })

defineProps<{
  items: MenuItem[]
  testidPrefix: string
  flipLeft: boolean
  flipUp: boolean
}>()

const emit = defineEmits<{ (e: 'run', item: MenuItem): void }>()
</script>
