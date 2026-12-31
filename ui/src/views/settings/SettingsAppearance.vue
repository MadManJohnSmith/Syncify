<template>
  <div class="space-y-8 animate-in fade-in duration-300">
    <p class="text-sm text-ink-2">
      The theme applies immediately and is saved for future sessions.
    </p>

    <!-- Spacing density selector synced with header toggle -->
    <div
      id="appearance-density"
      class="flex items-center justify-between gap-4 p-4 rounded-xl bg-surface border border-line"
      data-testid="settings-density-card"
    >
      <div class="space-y-0.5 min-w-0">
        <SectionHeading class="text-sm font-semibold text-ink">Spacing density</SectionHeading>
        <p class="text-xs text-ink-2">
          Switch between Cozy spacing and a Compact high-density layout across the app.
        </p>
      </div>
      <div
        class="inline-flex items-center bg-base border border-line rounded-lg p-0.5 shrink-0"
        role="group"
        aria-label="Spacing density"
        data-testid="settings-density-toggle"
      >
        <button
          type="button"
          data-testid="settings-density-cozy"
          class="min-h-8 px-3 rounded-md text-xs font-medium whitespace-nowrap transition-colors"
          :class="density === 'cozy' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
          :aria-pressed="density === 'cozy'"
          @click="setDensity('cozy')"
        >Cozy</button>
        <button
          type="button"
          data-testid="settings-density-compact"
          class="min-h-8 px-3 rounded-md text-xs font-medium whitespace-nowrap transition-colors"
          :class="density === 'compact' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
          :aria-pressed="density === 'compact'"
          @click="setDensity('compact')"
        >Compact</button>
      </div>
    </div>

    <!-- Standard system themes (G-02: default Ink) -->
    <section id="appearance-themes" class="grid grid-cols-1 md:grid-cols-2 gap-4" data-testid="appearance-themes">
      <article
        v-for="theme in standardThemes"
        :key="theme.id"
        :data-theme="theme.id"
        :data-testid="`theme-card-${theme.id}`"
        :class="[
          'p-4 rounded-xl bg-surface text-ink border transition-shadow',
          current === theme.id ? 'border-transparent ring-2 ring-accent' : 'border-line'
        ]"
      >
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <SectionHeading class="text-sm font-semibold">{{ theme.name }}</SectionHeading>
            <p class="text-xs text-ink-2 mt-0.5">{{ theme.description }}</p>
          </div>
          <span
            v-if="current === theme.id"
            class="material-symbols-outlined text-accent-ink text-[20px] shrink-0"
            title="Active theme"
          >check_circle</span>
        </div>

        <!-- Stitch 12 mini layout preview reading the card's own theme variables -->
        <div
          class="mt-3 h-16 rounded-lg border border-line p-2 flex flex-col justify-between"
          style="background: var(--bg-base)"
          aria-hidden="true"
        >
          <div class="flex items-center gap-2">
            <span class="w-2.5 h-2.5 rounded-full" style="background: var(--accent)"></span>
            <span class="h-1 w-10 rounded-full opacity-60" style="background: var(--text-1)"></span>
          </div>
          <div class="rounded px-2 py-1 flex items-center justify-between" style="background: var(--surface-1)">
            <span class="h-1 w-12 rounded-full opacity-80" style="background: var(--text-1)"></span>
            <span class="h-2.5 w-6 rounded-sm" style="background: var(--accent)"></span>
          </div>
        </div>

        <!-- Mini palette: chips read each theme's real tokens because
             the card itself carries its data-theme (zero duplicated hex here). -->
        <div class="flex gap-2 mt-3" aria-hidden="true">
          <span
            v-for="token in PALETTE_TOKENS"
            :key="token"
            class="w-6 h-6 rounded-md border border-line"
            :style="{ background: `var(${token})` }"
          ></span>
        </div>

        <button
          type="button"
          class="mt-3 min-h-8 px-3 py-1 rounded-lg text-xs font-medium transition-colors disabled:cursor-default"
          :class="current === theme.id
            ? 'bg-accent-soft text-accent-ink'
            : 'bg-accent text-on-accent hover:bg-accent-hover'"
          :disabled="current === theme.id"
          :aria-pressed="current === theme.id"
          @click="setTheme(theme.id)"
        >
          {{ current === theme.id ? 'Active theme' : 'Use this theme' }}
        </button>

        <!-- Chameleon-only control: scales the saturation of its tokens -->
        <label v-if="theme.id === 'camaleon'" class="block mt-4 text-xs text-ink-2">
          <span class="flex items-center justify-between">
            <span>Tint intensity</span>
            <span class="font-mono tabular-nums" data-testid="tint-intensity-value">{{ tintPercent }}%</span>
          </span>
          <input
            data-testid="tint-intensity"
            type="range"
            min="0"
            max="100"
            step="1"
            :value="tintPercent"
            :aria-valuetext="formatPercentValuetext(tintPercent)"
            class="w-full mt-1 h-1 accent-accent cursor-pointer"
            aria-label="Chameleon tint intensity"
            @input="onTintInput"
          >
        </label>
      </article>
    </section>

    <!-- Per-service music themes (AJ-05) - placed below and separated -->
    <div id="appearance-service-themes" class="pt-6 border-t border-line space-y-6">
      <div class="flex flex-col gap-1">
        <SectionHeading class="text-base font-semibold text-ink">Service themes</SectionHeading>
        <p class="text-xs text-ink-2">
          Color palettes based on the identity of each available music streaming service.
        </p>
      </div>

      <!-- Toggle for dynamic cover tinting (AJ-06) -->
      <div class="flex items-center justify-between p-4 rounded-xl bg-surface border border-line">
        <div class="space-y-0.5 pr-4">
          <div class="flex items-center gap-2">
            <span class="material-symbols-outlined text-accent-ink text-[20px]">palette</span>
            <span class="text-sm font-medium text-ink">Dynamic cover color</span>
          </div>
          <p class="text-xs text-ink-2">
            Lets every theme take its accent color from the cover art of the playing track, adjusted to stay readable.
          </p>
        </div>
        <button
          type="button"
          role="switch"
          data-testid="toggle-dynamic-cover"
          aria-label="Dynamic cover color"
          :aria-checked="dynamicCoverEnabled"
          class="target-min inline-flex shrink-0 cursor-pointer items-center justify-center rounded-full focus-visible:focus-ring"
          @click="setDynamicCover(!dynamicCoverEnabled)"
        >
          <span
            aria-hidden="true"
            :class="[
              'relative inline-flex h-6 w-11 shrink-0 rounded-full border-2 transition-colors duration-200 ease-in-out',
              dynamicCoverEnabled ? 'bg-accent border-transparent' : 'bg-elevated border-line'
            ]"
          >
            <span
              :class="[
                'pointer-events-none inline-block h-5 w-5 transform rounded-full shadow-sm ring-0 transition duration-200 ease-in-out',
                dynamicCoverEnabled ? 'translate-x-5 bg-on-accent' : 'translate-x-0 bg-ink-2'
              ]"
            />
          </span>
        </button>
      </div>

      <!-- Service themes grid -->
      <section class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4" data-testid="appearance-service-themes">
        <article
          v-for="theme in serviceThemes"
          :key="theme.id"
          :data-theme="theme.id"
          :data-testid="`theme-card-${theme.id}`"
          :class="[
            'p-4 rounded-xl bg-surface text-ink border transition-shadow',
            current === theme.id ? 'border-transparent ring-2 ring-accent' : 'border-line'
          ]"
        >
          <div class="flex items-start justify-between gap-3">
            <div class="min-w-0">
              <SectionHeading :offset="1" class="text-sm font-semibold">{{ theme.name }}</SectionHeading>
              <p class="text-xs text-ink-2 mt-0.5">{{ theme.description }}</p>
            </div>
            <span
              v-if="current === theme.id"
              class="material-symbols-outlined text-accent-ink text-[20px] shrink-0"
              title="Active theme"
            >check_circle</span>
          </div>

          <!-- Stitch 12 mini layout preview reading the card's own theme variables -->
          <div
            class="mt-3 h-16 rounded-lg border border-line p-2 flex flex-col justify-between"
            style="background: var(--bg-base)"
            aria-hidden="true"
          >
            <div class="flex items-center gap-2">
              <span class="w-2.5 h-2.5 rounded-full" style="background: var(--accent)"></span>
              <span class="h-1 w-10 rounded-full opacity-60" style="background: var(--text-1)"></span>
            </div>
            <div class="rounded px-2 py-1 flex items-center justify-between" style="background: var(--surface-1)">
              <span class="h-1 w-12 rounded-full opacity-80" style="background: var(--text-1)"></span>
              <span class="h-2.5 w-6 rounded-sm" style="background: var(--accent)"></span>
            </div>
          </div>

          <!-- Service mini palette -->
          <div class="flex gap-2 mt-3" aria-hidden="true">
            <span
              v-for="token in PALETTE_TOKENS"
              :key="token"
              class="w-6 h-6 rounded-md border border-line"
              :style="{ background: `var(${token})` }"
            ></span>
          </div>

          <button
            type="button"
            class="mt-3 min-h-8 px-3 py-1 rounded-lg text-xs font-medium transition-colors disabled:cursor-default"
            :class="current === theme.id
              ? 'bg-accent-soft text-accent-ink'
              : 'bg-accent text-on-accent hover:bg-accent-hover'"
            :disabled="current === theme.id"
            :aria-pressed="current === theme.id"
            @click="setTheme(theme.id)"
          >
            {{ current === theme.id ? 'Active theme' : 'Use this theme' }}
          </button>
        </article>
      </section>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { SectionHeading } from '@/components/ui'
import { useTheme } from '@/composables/useTheme'
import { useDensity } from '@/composables/useDensity'
import { tintIntensity, setTintIntensity } from '@/composables/useTint'
import { formatPercentValuetext } from '@/utils/sliderValuetext'

const PALETTE_TOKENS = [
  '--bg-base',
  '--surface-1',
  '--surface-2',
  '--accent',
  '--text-1',
  '--text-2',
]

const {
  standardThemes,
  serviceThemes,
  current,
  setTheme,
  dynamicCoverEnabled,
  setDynamicCover,
} = useTheme()

const { density, setDensity } = useDensity()

const tintPercent = computed(() => Math.round(tintIntensity.value * 100))

function onTintInput(event: Event) {
  const value = Number((event.target as HTMLInputElement).value) / 100
  setTintIntensity(value)
}
</script>
