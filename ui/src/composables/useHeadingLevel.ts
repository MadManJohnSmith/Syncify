import {
  computed,
  inject,
  provide,
  toValue,
  type ComputedRef,
  type InjectionKey,
  type MaybeRefOrGetter,
} from 'vue'

export type HeadingLevel = 1 | 2 | 3 | 4 | 5 | 6

/**
 * Provides the active heading depth from `PageHeader`, `BaseModal`, or section
 * containers so descendant `SectionHeading` instances compute `parentLevel + 1`
 * without skipping heading levels (WCAG 2.2 SC 1.3.1 / SC 2.4.6).
 */
export const HEADING_LEVEL_KEY: InjectionKey<ComputedRef<HeadingLevel>> = Symbol('heading-level')

export function clampHeadingLevel(level: number): HeadingLevel {
  if (!Number.isFinite(level) || level <= 1) return 1
  if (level >= 6) return 6
  return Math.round(level) as HeadingLevel
}

export function provideHeadingLevel(
  level: MaybeRefOrGetter<HeadingLevel>,
): ComputedRef<HeadingLevel> {
  const resolved = computed<HeadingLevel>(() => clampHeadingLevel(toValue(level)))
  provide(HEADING_LEVEL_KEY, resolved)
  return resolved
}

export function useHeadingLevel(override?: MaybeRefOrGetter<HeadingLevel | undefined>) {
  const injected = inject(HEADING_LEVEL_KEY, null)
  const parentLevel = computed<HeadingLevel>(() => (injected ? injected.value : 1))
  const nextLevel = computed<HeadingLevel>(() => {
    const explicit = override !== undefined ? toValue(override) : undefined
    if (explicit !== undefined) return clampHeadingLevel(explicit)
    return clampHeadingLevel(parentLevel.value + 1)
  })

  return {
    parentLevel,
    nextLevel,
    provideHeadingLevel,
  }
}
