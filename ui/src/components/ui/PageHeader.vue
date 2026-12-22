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
/* One height on every screen (#6 of the v0.6.6 test pass): the card is
   exactly --density-header-h tall (84px Cozy, 64px Compact) whatever it
   holds. Eyebrow, title line and one subtitle line always fit; a long
   subtitle is cut with an ellipsis and the actions never wrap. Only below
   768px, where the actions cannot sit beside the title, the card may grow. */
.page-header {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  box-sizing: border-box;
  height: var(--density-header-h);
  padding: 0 var(--density-panel-pad);
  border-radius: var(--radius-lg);
  background: var(--surface-1);
  border: 1px solid var(--border);
}
.page-header__lead {
  display: flex;
  flex: 1 1 auto;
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
.page-header__actions {
  display: flex;
  flex-wrap: nowrap;
  flex-shrink: 0;
  align-items: center;
  gap: var(--space-2);
}
@media (max-width: 767px) {
  .page-header {
    flex-wrap: wrap;
    height: auto;
    min-height: var(--density-header-h);
    padding-block: var(--density-card-pad);
  }
  .page-header__actions { flex-wrap: wrap; }
}
</style>
