<script setup lang="ts">
/**
 * Tarjeta de filtros estándar de la app (la de 06 · Downloads en Stitch):
 * un grupo de píldoras (pestañas de categoría con icono y recuento) a la
 * izquierda y, a la derecha, el campo de filtrar y los selects que pase cada
 * vista por el slot `controls`. Toda vista con filtros usa esta tarjeta.
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS, type IconName } from '@/design/icons'

export interface FilterOption {
  value: string
  label: string
  icon?: IconName
  /** Recuento opcional; se muestra como «Label (1,234)». */
  count?: number | null
  disabled?: boolean
  /** data-testid de la píldora, para que las vistas conserven sus pruebas. */
  testid?: string
}

const props = withDefaults(
  defineProps<{
    options?: FilterOption[]
    /** Etiqueta accesible del grupo de píldoras. */
    label: string
    /** Muestra el campo de filtrar. */
    searchable?: boolean
    searchPlaceholder?: string
    /** Nombre accesible del campo cuando el placeholder se queda corto. */
    searchLabel?: string
    /** Ancho del campo; el estándar es 12rem (w-48 de Stitch). */
    searchWidth?: string
  }>(),
  { options: () => [], searchable: false, searchPlaceholder: 'Filter…', searchWidth: '12rem' },
)

const selected = defineModel<string>({ default: '' })
const query = defineModel<string>('query', { default: '' })

const fmt = new Intl.NumberFormat('en-US')
const labelled = computed(() =>
  props.options.map((o) => ({
    ...o,
    text: o.count === undefined || o.count === null ? o.label : `${o.label} (${fmt.format(o.count)})`,
  })),
)

function onKey(event: KeyboardEvent, index: number) {
  if (event.key !== 'ArrowRight' && event.key !== 'ArrowLeft') return
  const enabled = labelled.value.filter((o) => !o.disabled)
  if (!enabled.length) return
  const current = enabled.findIndex((o) => o.value === labelled.value[index].value)
  const step = event.key === 'ArrowRight' ? 1 : -1
  const next = enabled[(current + step + enabled.length) % enabled.length]
  selected.value = next.value
  const group = (event.currentTarget as HTMLElement).parentElement
  const target = Array.from(group?.querySelectorAll<HTMLElement>('[data-filter-value]') ?? [])
    .find((el) => el.dataset.filterValue === next.value)
  target?.focus()
  event.preventDefault()
}
</script>

<template>
  <section class="filter-bar" data-testid="filter-bar">
    <div v-if="labelled.length" class="filter-bar__pills" role="tablist" :aria-label="label">
      <button
        v-for="(o, i) in labelled"
        :key="o.value"
        type="button"
        role="tab"
        :data-filter-value="o.value"
        :data-testid="o.testid"
        :aria-selected="selected === o.value"
        :tabindex="selected === o.value ? 0 : -1"
        :disabled="o.disabled"
        class="filter-pill"
        :class="selected === o.value ? 'filter-pill--on' : 'filter-pill--off'"
        @click="selected = o.value"
        @keydown="onKey($event, i)"
      >
        <AppIcon v-if="o.icon" :name="o.icon" size="xs" :active="selected === o.value" />
        <span>{{ o.text }}</span>
      </button>
    </div>
    <div v-if="searchable || $slots.controls" class="filter-bar__controls">
      <div v-if="searchable" class="filter-search" :style="{ width: searchWidth }">
        <AppIcon :name="ICONS.library.filter" size="xs" class="filter-search__icon" />
        <input
          v-model="query"
          type="search"
          class="filter-field filter-search__input"
          :aria-label="searchLabel ?? searchPlaceholder"
          :placeholder="searchPlaceholder"
        />
        <button
          v-if="query"
          type="button"
          class="filter-search__clear"
          aria-label="Clear the filter text"
          @click="query = ''"
        >
          <AppIcon :name="ICONS.nav.close" size="xs" />
        </button>
      </div>
      <slot name="controls" />
    </div>
    <div v-if="$slots.trailing" class="filter-bar__trailing">
      <slot name="trailing" />
    </div>
  </section>
</template>

<style scoped>
/* Recetas de la tarjeta de filtros de 06 · Downloads, por token. El tamaño de
   letra y el alto de los controles suben a 12px/32px por la regla de objetivos
   mínimos del sistema (design-scale). */
.filter-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-3);
  border-radius: 12px;
  background: var(--surface-1);
  border: 1px solid var(--border);
}
.filter-bar__pills {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-1);
  border-radius: 9999px;
  background: var(--surface-lowest);
  border: 1px solid var(--border);
}
.filter-pill {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  min-height: var(--target-min);
  padding: var(--space-1) var(--space-3-5);
  border-radius: 9999px;
  border: 1px solid transparent;
  font-size: 12px;
  font-weight: 700;
  line-height: 16px;
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--motion-fast) var(--motion-ease), border-color var(--motion-fast) var(--motion-ease),
    background-color var(--motion-fast) var(--motion-ease);
}
.filter-pill:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
}
.filter-pill:disabled {
  opacity: 0.4;
  pointer-events: none;
}
.filter-pill--on {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
  box-shadow: var(--shadow-elev-1);
}
.filter-pill--off {
  background: transparent;
  border-color: var(--border);
  color: var(--text-2);
}
.filter-pill--off:hover {
  color: var(--text-1);
  border-color: color-mix(in srgb, var(--accent) 40%, transparent);
}
.filter-bar__controls {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}
.filter-search {
  position: relative;
  max-width: 100%;
}
.filter-search__icon {
  position: absolute;
  left: var(--space-2-5);
  top: 50%;
  transform: translateY(-50%);
  color: var(--text-2);
  pointer-events: none;
}
.filter-search__input {
  width: 100%;
  padding-left: 28px;
  padding-right: 28px;
}
.filter-search__input::-webkit-search-cancel-button { display: none; }
.filter-search__clear {
  position: absolute;
  right: 0;
  top: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: var(--target-min);
  height: var(--target-min);
  color: var(--text-2);
}
.filter-search__clear:hover { color: var(--text-1); }
/* Campo y selects de la tarjeta: 32px de alto, radio 8, fondo hundido. Los
   selects llegan por el slot, así que se alcanzan con :slotted. */
.filter-field,
.filter-bar__controls :slotted(select),
.filter-bar__controls :slotted(.filter-field) {
  height: var(--target-min);
  padding: 0 var(--space-2-5);
  border-radius: var(--radius-md);
  border: 1px solid var(--border);
  background: var(--surface-lowest);
  color: var(--text-1);
  font-size: 12px;
  max-width: 14rem;
}
.filter-search__input.filter-field { padding-left: 28px; padding-right: 28px; max-width: none; }
.filter-field::placeholder { color: var(--text-2); }
.filter-field:focus-visible,
.filter-bar__controls :slotted(select:focus-visible),
.filter-search__clear:focus-visible {
  outline: none;
  box-shadow: var(--focus-ring);
}
.filter-bar__trailing {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}
.filter-bar__trailing:empty { display: none; }
/* Botón de píldora suelto (p. ej. «Hide history») con el mismo trazo. */
.filter-bar :slotted(.filter-chip) {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: var(--target-min);
  padding: 0 var(--space-3);
  border-radius: 9999px;
  border: 1px solid var(--border);
  background: transparent;
  color: var(--text-2);
  font-size: 12px;
  font-weight: 600;
}
.filter-bar :slotted(.filter-chip:hover) { color: var(--text-1); border-color: color-mix(in srgb, var(--accent) 40%, transparent); }
</style>
