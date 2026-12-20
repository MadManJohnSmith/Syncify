<script setup lang="ts">
/**
 * Official mark of a streaming, metadata or lyrics service. Falls back to a
 * Material icon when the app ships no logo for that id, so callers can drop it
 * in anywhere a service is named.
 */
import { computed } from 'vue'
import { normalizeServiceKey, resolveServiceLogo } from '@/utils/serviceLogos'

type LogoSize = 'xs' | 'sm' | 'md' | 'lg' | 'xl'

const props = withDefaults(
  defineProps<{
    service: string | null | undefined
    size?: LogoSize
    /** Decorative marks hide from assistive tech; the service is named in text next to them. */
    decorative?: boolean
    fallbackIcon?: string
  }>(),
  { size: 'md', decorative: true, fallbackIcon: 'cloud' },
)

const SIZE_CLASSES: Record<LogoSize, string> = {
  xs: 'h-3 w-3',
  sm: 'h-4 w-4',
  md: 'h-5 w-5',
  lg: 'h-6 w-6',
  xl: 'h-8 w-8',
}

const logo = computed(() => resolveServiceLogo(props.service))
const sizeClass = computed(() => SIZE_CLASSES[props.size])
const fallback = computed(() =>
  normalizeServiceKey(props.service) === 'local' ? 'folder' : props.fallbackIcon,
)
</script>

<template>
  <img
    v-if="logo"
    :src="logo.src"
    :alt="decorative ? '' : logo.label"
    :aria-hidden="decorative ? 'true' : undefined"
    :data-service-logo="logo.key"
    class="service-logo shrink-0 object-contain"
    :class="[sizeClass, logo.monoDark ? 'service-logo--mono-dark' : '']"
    draggable="false"
  >
  <span
    v-else
    class="material-symbols-outlined shrink-0 leading-none"
    :class="size === 'xs' ? 'text-[12px]' : size === 'sm' ? 'text-[16px]' : size === 'md' ? 'text-[20px]' : size === 'lg' ? 'text-[24px]' : 'text-[32px]'"
    aria-hidden="true"
  >{{ fallback }}</span>
</template>
