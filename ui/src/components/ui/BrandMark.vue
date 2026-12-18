<script setup lang="ts">
/**
 * The one place Syncify's brand is drawn: header, splash, onboarding and any
 * other spot that shows the logo. The final isotype and logotype (made in
 * Stitch) replace the placeholder here, as inline SVG painted with theme
 * tokens (`currentColor`, `--accent`), so every theme recolours the mark and
 * no other file has to change.
 *
 * Until those SVGs land it draws the interim mark: an accent tile with the
 * waveform glyph, and the name in the UI type.
 */
import { computed } from 'vue'
import AppIcon from './AppIcon.vue'
import { ICONS } from '@/design/icons'

const props = withDefaults(
  defineProps<{
    /** isotype: the symbol alone; lockup: symbol and name side by side. */
    variant?: 'isotype' | 'lockup'
    /** Tile edge in px: 28 header, 96 onboarding, 112 splash. */
    size?: number
  }>(),
  { variant: 'lockup', size: 28 },
)

const tileStyle = computed(() => ({
  width: `${props.size}px`,
  height: `${props.size}px`,
  borderRadius: `${Math.round(props.size * 0.25)}px`,
  fontSize: `${Math.round(props.size * 0.62)}px`,
}))
const nameStyle = computed(() => ({ fontSize: `${Math.max(18, Math.round(props.size * 0.64))}px` }))
</script>

<template>
  <span class="brand-mark" :class="`is-${variant}`" data-testid="brand-mark">
    <span class="brand-mark__tile" :style="tileStyle" aria-hidden="true">
      <AppIcon :name="ICONS.media.brand" class="brand-mark__glyph" />
    </span>
    <span v-if="variant === 'lockup'" class="brand-mark__name" :style="nameStyle">Syncify</span>
  </span>
</template>

<style scoped>
.brand-mark {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
}
.brand-mark__tile {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  background: var(--accent);
  color: var(--on-accent);
  flex-shrink: 0;
}
.brand-mark__glyph {
  font-size: inherit !important;
}
.brand-mark__name {
  font-weight: 700;
  letter-spacing: -0.01em;
  color: var(--text-1);
  line-height: 1;
}
</style>
