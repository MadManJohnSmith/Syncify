<script setup lang="ts">
/**
 * The page header card every screen opens with (Stitch, 06 · Downloads and
 * the rest): an icon tile, the sidebar group as eyebrow, the title with
 * optional badges, one line of description and the screen's actions.
 *
 * The eyebrow is the sidebar group the page lives in (breadcrumbs = sidebar
 * groups), so pass it from `navigation.ts` rather than inventing one.
 */
import { provide } from 'vue'
import AppIcon from './AppIcon.vue'
import type { IconName } from '@/design/icons'
import { provideHeadingLevel } from '@/composables/useHeadingLevel'
import { PLAIN_COUNTS_KEY } from './plainCounts'

// #19 (pruebas v0.6.6): ninguna cabecera lleva píldoras de conteo. Lo que una
// vista pasa en `#badges` se pinta como texto en la línea del subtítulo, y
// AppBadge/StatusPill dentro de la cabecera se ven sin fondo ni borde.
provide(PLAIN_COUNTS_KEY, true)

const props = withDefaults(
  defineProps<{
    icon: IconName
    title: string
    eyebrow?: string | null
    subtitle?: string | null
    /** Heading level; a page has one h1. */
    level?: 1 | 2
    /** id of the heading, for aria-labelledby elsewhere on the page. */
    titleId?: string
  }>(),
  { eyebrow: null, subtitle: null, level: 1, titleId: undefined },
)

provideHeadingLevel(() => props.level)
</script>

<template>
  <section class="page-header" data-testid="page-header">
    <div class="page-header__lead">
      <div class="page-header__tile" aria-hidden="true">
        <AppIcon :name="icon" size="lg" active />
      </div>
      <div class="min-w-0">
        <span v-if="eyebrow" class="page-header__eyebrow">{{ eyebrow }}</span>
        <div class="page-header__titleline">
          <component :is="level === 1 ? 'h1' : 'h2'" :id="titleId" class="page-header__title" :title="title">{{ title }}</component>
        </div>
        <div v-if="subtitle || $slots.subtitle || $slots.badges" class="page-header__subtitle">
          <span v-if="$slots.badges" class="page-header__counts"><slot name="badges" /></span>
          <span v-if="$slots.badges && (subtitle || $slots.subtitle)" class="page-header__sep" aria-hidden="true">·</span>
          <slot name="subtitle">{{ subtitle }}</slot>
        </div>
      </div>
    </div>
    <div v-if="$slots.actions" class="page-header__actions">
      <slot name="actions" />
    </div>
  </section>
</template>

<style scoped>
/* One height on every screen (#6 of the v0.6.6 test pass): the card is
   --density-header-h tall (84px Cozy, 64px Compact) while everything fits on
   one row. X-43: when the actions don't fit beside the title they wrap to a
   second row and the card grows, instead of clipping them or squeezing the
   title away. It follows the content width, not the window width. */
.page-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--density-header-row-gap) var(--space-4);
  box-sizing: border-box;
  min-height: var(--density-header-h);
  padding: var(--density-header-pad-y) var(--density-panel-pad);
  border-radius: var(--radius-lg);
  background: var(--surface-1);
  border: 1px solid var(--border);
}
.page-header__lead {
  display: flex;
  flex: 1 1 16rem;
  align-items: center;
  gap: var(--space-3-5);
  min-width: min(16rem, 100%);
}
.page-header__tile {
  display: flex;
  align-items: center;
  justify-content: center;
  width: 40px;
  height: 40px;
  flex-shrink: 0;
  border-radius: var(--radius-lg);
  background: var(--accent-tint);
  border: 1px solid color-mix(in srgb, var(--accent) 40%, transparent);
  color: var(--accent-ink);
}
.page-header__eyebrow {
  display: block;
  font-size: 10px;
  font-weight: 600;
  line-height: 12px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--accent-ink);
}
.page-header__titleline {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  height: 24px;
}
.page-header__title {
  font-size: 20px;
  font-weight: 700;
  line-height: 24px;
  color: var(--text-1);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  min-width: 0;
}
.page-header__subtitle {
  margin-top: 2px;
  font-size: 12px;
  line-height: 16px;
  max-height: 16px;
  color: var(--text-2);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.page-header__counts {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  color: var(--text-1);
  font-weight: 600;
}
/* C-62: several badges are plain text here; keep them apart. */
.page-header__counts > :slotted(:not(:first-child))::before {
  content: '·';
  margin-right: var(--space-2);
  color: var(--text-3);
}
.page-header__sep { margin: 0 6px; color: var(--text-3); }
.page-header__actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  align-items: center;
  gap: var(--space-2);
  min-width: 0;
  max-width: 100%;
  margin-left: auto;
}
.page-header__actions > :slotted(*) { max-width: 100%; }
</style>
