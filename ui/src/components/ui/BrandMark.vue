<script setup lang="ts">
/**
 * The one place Syncify's brand is drawn: header, splash, onboarding and any
 * other spot that shows the logo. Shapes come from design/brand.ts (the
 * final mark made in Stitch); colours come from the --logo-* tokens, so
 * every theme recolours the mark and no other file has to change.
 */
import { computed } from 'vue'
import { BRAND_ISOTYPE, BRAND_LOCKUP, brandSeamWidth } from '@/design/brand'

const props = withDefaults(
  defineProps<{
    /** isotype: the symbol alone; lockup: symbol and name side by side. */
    variant?: 'isotype' | 'lockup'
    /** Drawn height in px: 28 header, 96 onboarding, 112 splash. */
    size?: number
    /** Accessible name; pass null where text next to it already names the app. */
    label?: string | null
  }>(),
  { variant: 'lockup', size: 28, label: 'Syncify' },
)

const viewBox = computed(() => (props.variant === 'lockup' ? BRAND_LOCKUP.viewBox : BRAND_ISOTYPE.viewBox))
const width = computed(() => {
  const [, , w, h] = viewBox.value.split(/\s+/).map(Number)
  return Math.round((props.size * w) / h)
})
const seamWidth = computed(() => brandSeamWidth(props.size))
</script>

<template>
  <span class="brand-mark" :class="`is-${variant}`" data-testid="brand-mark">
    <svg
      :viewBox="viewBox"
      :width="width"
      :height="size"
      :role="label ? 'img' : undefined"
      :aria-label="label ?? undefined"
      :aria-hidden="label ? undefined : 'true'"
      focusable="false"
    >
      <path :d="BRAND_ISOTYPE.facetA" class="brand-mark__facet-a" />
      <path :d="BRAND_ISOTYPE.facetB" class="brand-mark__facet-b" />
      <path
        :d="BRAND_ISOTYPE.seam"
        class="brand-mark__seam"
        fill="none"
        :stroke-width="seamWidth"
        stroke-linejoin="miter"
        stroke-linecap="round"
      />
      <g v-if="variant === 'lockup'" :transform="BRAND_LOCKUP.nameTransform">
        <path :d="BRAND_LOCKUP.nameBone" class="brand-mark__bone" />
        <path :d="BRAND_LOCKUP.nameAccent" class="brand-mark__facet-b" />
      </g>
    </svg>
  </span>
</template>

<style scoped>
.brand-mark {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;
  line-height: 0;
}
.brand-mark__facet-a { fill: var(--logo-facet-a); }
.brand-mark__facet-b { fill: var(--logo-facet-b); }
.brand-mark__seam { stroke: var(--logo-seam); }
.brand-mark__bone { fill: var(--logo-bone); }
</style>
