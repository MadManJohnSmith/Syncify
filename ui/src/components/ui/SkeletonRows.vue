<script setup lang="ts">
/**
 * Shared loading placeholder (States & Modals "Carga / skeleton"). `rows` for
 * lists and tables, `grid` for album covers, `avatars` for artists. The label
 * is read by screen readers; the shapes are hidden from them.
 */
withDefaults(
  defineProps<{
    variant?: 'rows' | 'grid' | 'avatars'
    count?: number
    label?: string
  }>(),
  { variant: 'rows', count: 6, label: 'Loading…' },
)
</script>

<template>
  <div class="skeleton" :class="`is-${variant}`" role="status" aria-live="polite">
    <span class="sr-only">{{ label }}</span>
    <template v-if="variant === 'rows'">
      <div v-for="n in count" :key="n" class="skeleton-row" aria-hidden="true">
        <span class="skeleton-thumb"></span>
        <span class="skeleton-lines">
          <span class="skeleton-line is-wide"></span>
          <span class="skeleton-line is-narrow"></span>
        </span>
        <span class="skeleton-line is-end"></span>
      </div>
    </template>
    <template v-else>
      <div v-for="n in count" :key="n" class="skeleton-card" aria-hidden="true">
        <span :class="variant === 'grid' ? 'skeleton-cover' : 'skeleton-avatar'"></span>
        <span class="skeleton-line is-wide"></span>
        <span class="skeleton-line is-narrow"></span>
      </div>
    </template>
  </div>
</template>

<style scoped>
.skeleton.is-rows { display: flex; flex-direction: column; gap: var(--space-2); }
.skeleton.is-grid,
.skeleton.is-avatars {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
  gap: var(--space-4);
}
.skeleton-row {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  height: var(--density-row-height, 44px);
  padding: 0 var(--space-2);
  border-radius: var(--radius-md);
  background: color-mix(in srgb, var(--surface-1) 50%, transparent);
}
.skeleton-card { display: flex; flex-direction: column; gap: var(--space-2); }
.skeleton-thumb,
.skeleton-line,
.skeleton-cover,
.skeleton-avatar {
  display: block;
  background: var(--surface-2);
  animation: skeleton-pulse 1.4s ease-in-out infinite;
}
.skeleton-thumb { width: 32px; height: 32px; flex-shrink: 0; border-radius: var(--radius-sm); }
.skeleton-lines { display: flex; flex: 1; flex-direction: column; gap: var(--space-1); }
.skeleton-line { height: 10px; border-radius: 9999px; }
.skeleton-line.is-wide { width: 66%; }
.skeleton-line.is-narrow { width: 33%; height: 8px; }
.skeleton-line.is-end { width: 40px; flex-shrink: 0; }
.skeleton-cover { aspect-ratio: 1; border-radius: var(--radius-md); }
.skeleton-avatar { width: 64px; height: 64px; border-radius: 9999px; align-self: center; }
@keyframes skeleton-pulse { 50% { opacity: 0.45; } }
@media (prefers-reduced-motion: reduce) {
  .skeleton-thumb, .skeleton-line, .skeleton-cover, .skeleton-avatar { animation: none; }
}
</style>
