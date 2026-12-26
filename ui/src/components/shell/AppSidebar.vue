<template>
  <!-- Barra lateral agrupada (Stitch «Estructura Base», Tinta): Dashboard
       suelto y tres grupos con encabezado (Collection, Sync & Transfer,
       Enrichment). Logs y Settings viven en la barra de estado.
       256px expandida, 72px colapsada a iconos; en ventanas estrechas es un
       panel superpuesto que se abre desde la cabecera o desde «More».
       Su altura sale del estiramiento del contenedor flex, no de `h-full`: con
       `h-full` llegaba bajo la barra de estado y la tapaba (#799). -->
  <aside
    id="app-nav-drawer"
    data-testid="nav-drawer"
    aria-label="Main navigation"
    :data-collapsed="collapsed ? 'true' : 'false'"
    :class="[
      'bg-shell border-r border-line flex flex-col shrink-0 min-h-0 transition-[width] duration-(--motion-standard) ease-(--motion-ease)',
      'fixed lg:static top-[68px] bottom-0 left-0 z-[180] lg:z-auto',
      collapsed ? 'w-[72px]' : 'w-64 max-w-[85vw]',
      overlay && 'shadow-2xl',
    ]"
  >
    <div
      class="flex items-center shrink-0 pt-3 pb-1 px-3"
      :class="collapsed ? 'justify-center' : 'justify-between'"
    >
      <span
        v-if="!collapsed"
        class="px-2 text-[10px] font-semibold uppercase tracking-wider text-ink-2"
      >Navigation</span>
      <button
        v-if="!overlay"
        type="button"
        data-testid="nav-drawer-toggle"
        aria-controls="app-nav-drawer"
        :aria-expanded="!collapsed"
        :aria-label="collapsed ? 'Expand sidebar' : 'Collapse sidebar'"
        :title="collapsed ? 'Expand sidebar' : 'Collapse sidebar'"
        class="target-min w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-surface hover:text-ink transition-colors"
        @click="emit('toggle')"
      >
        <span class="material-symbols-outlined text-[20px]" aria-hidden="true">{{ collapsed ? 'left_panel_open' : 'left_panel_close' }}</span>
      </button>
    </div>

    <!-- El pie reserva la altura medida de la barra de estado (UI-CORR-1):
         sin ella, el dock del reproductor quedaba debajo de la barra fija. -->
    <div
      class="flex-1 min-h-0 flex flex-col px-3"
      style="padding-bottom: calc(var(--status-bar-h, 48px) + 12px)"
    >
      <nav
        class="flex-1 min-h-0 overflow-y-auto overflow-x-hidden space-y-3 pt-1"
        aria-label="Views"
      >
        <div
          v-for="(group, index) in NAV_GROUPS"
          :key="group.id"
          :class="index > 0 ? 'pt-3 border-t border-line' : ''"
          :data-testid="`nav-group-${group.id}`"
        >
          <p
            v-if="group.label && !collapsed"
            class="px-3 pb-2 text-[10px] font-semibold uppercase tracking-wider text-ink-2"
          >{{ group.label }}</p>
          <div class="space-y-0.5 min-w-0" :class="collapsed ? 'flex flex-col items-center' : ''">
            <router-link
              v-for="item in group.items"
              :key="item.to"
              :to="item.to"
              :data-testid="item.testid"
              :data-tour="item.tour"
              :aria-current="isItemActive(item, routePath) ? 'page' : undefined"
              :title="collapsed ? item.label : undefined"
              :aria-label="collapsed ? item.label : undefined"
              :class="[
                'flex items-center gap-3 rounded-lg text-[13px] transition-colors',
                collapsed ? 'justify-center w-10 h-10' : 'px-(--density-nav-pad-x) py-(--density-nav-pad-y)',
                isItemActive(item, routePath)
                  ? 'bg-accent-soft text-ink font-semibold ring-1 ring-inset ring-line-strong'
                  : 'text-ink-2 font-medium hover:bg-surface hover:text-ink',
              ]"
            >
              <span
                class="material-symbols-outlined text-[20px] leading-none shrink-0"
                :class="isItemActive(item, routePath) ? 'material-symbols-filled text-accent' : ''"
                aria-hidden="true"
              >{{ item.icon }}</span>
              <span v-if="!collapsed" class="whitespace-nowrap">{{ item.label }}</span>
            </router-link>
          </div>
        </div>
      </nav>

      <SidebarPlayerDock :track="track" :collapsed="collapsed" @open="emit('open-player')" />
    </div>
  </aside>
</template>

<script setup lang="ts">
import SidebarPlayerDock from './SidebarPlayerDock.vue'
import { NAV_GROUPS, isItemActive } from './navigation'
import type { PlayerTrack } from '../../composables/usePlayer'

defineProps<{
  collapsed: boolean
  overlay: boolean
  routePath: string
  track: PlayerTrack | null
}>()

const emit = defineEmits<{
  (e: 'toggle'): void
  (e: 'open-player'): void
}>()
</script>
