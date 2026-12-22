<script setup lang="ts">
/**
 * The page header card every screen opens with (Stitch, 06 · Downloads and
 * the rest): an icon tile, the sidebar group as eyebrow, the title with
 * optional badges, one line of description and the screen's actions.
 *
 * The eyebrow is the sidebar group the page lives in (breadcrumbs = sidebar
 * groups), so pass it from `navigation.ts` rather than inventing one.
 */
import AppIcon from './AppIcon.vue'
import type { IconName } from '@/design/icons'

withDefaults(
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
          <component :is="level === 1 ? 'h1' : 'h2'" :id="titleId" class="page-header__title">{{ title }}</component>
          <slot name="badges" />
        </div>
        <div v-if="subtitle || $slots.subtitle" class="page-header__subtitle">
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
.page-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  min-height: var(--density-header-h);
  padding: var(--density-card-pad) var(--density-panel-pad);
  border-radius: var(--radius-lg);
  background: var(--surface-1);
  border: 1px solid var(--border);
}
.page-header__lead {
  display: flex;
  align-items: center;
  gap: var(--space-3-5);
  min-width: 0;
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
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--accent-ink);
}
.page-header__titleline {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}
.page-header__title {
  font-size: 20px;
  font-weight: 700;
  line-height: 1.25;
  color: var(--text-1);
}
.page-header__subtitle {
  margin-top: 2px;
  font-size: 12px;
  color: var(--text-2);
}
.page-header__actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}
</style>
