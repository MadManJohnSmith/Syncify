<template>
  <!-- Dock del reproductor al pie de la barra lateral (Stitch «Estructura
       Base»): la tarjeta abre el reproductor completo y, con algo sonando y la
       barra expandida, lleva anterior / reproducir / siguiente y el tiempo. El
       borde de la tarjeta se rellena con el avance de la pista. -->
  <div
    class="shrink-0 mt-2 rounded-xl p-px"
    :class="collapsed ? 'flex justify-center' : ''"
    :style="ringStyle"
    data-testid="sidebar-player-dock"
  >
    <div
      class="rounded-[11px] bg-surface"
      :class="track && !collapsed ? 'p-2' : 'p-1'"
    >
      <NowPlayingNavButton :track="track" :collapsed="collapsed" @open="emit('open')" />
      <div
        v-if="track && !collapsed"
        class="flex items-center justify-between gap-2 px-1 pt-1.5"
        data-testid="sidebar-player-controls"
      >
        <span class="text-[10px] font-medium text-ink-3 tabular-nums" data-testid="sidebar-player-time">
          {{ formatTime(positionSec) }} / {{ formatTime(durationSec) }}
        </span>
        <div class="flex items-center gap-0.5">
          <button
            type="button"
            class="w-6 h-6 rounded-md flex items-center justify-center text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
            title="Previous track"
            aria-label="Previous track"
            data-testid="sidebar-player-prev"
            @click="previous"
          >
            <span class="material-symbols-outlined text-[16px]">skip_previous</span>
          </button>
          <button
            type="button"
            class="w-7 h-7 rounded-full flex items-center justify-center bg-accent-soft text-ink hover:bg-elevated transition-colors"
            :title="statusView.label"
            :aria-label="statusView.label"
            :data-status="playbackStatus"
            data-testid="sidebar-player-toggle"
            @click="toggle"
          >
            <span
              v-if="statusView.spinner"
              class="block h-3.5 w-3.5 border-2 border-current border-t-transparent rounded-full animate-spin"
              aria-hidden="true"
            ></span>
            <span
              v-else
              class="material-symbols-outlined text-[16px] material-symbols-filled"
              :class="{ 'text-warn': playbackStatus === 'error' || playbackStatus === 'unavailable' }"
            >{{ statusView.icon }}</span>
          </button>
          <button
            type="button"
            class="w-6 h-6 rounded-md flex items-center justify-center text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
            title="Next track"
            aria-label="Next track"
            data-testid="sidebar-player-next"
            @click="next"
          >
            <span class="material-symbols-outlined text-[16px]">skip_next</span>
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
import { computed, ref } from 'vue'
import NowPlayingNavButton from '../player/NowPlayingNavButton.vue'
import { usePlayer, type PlayerTrack } from '../../composables/usePlayer'
import { describePlaybackStatus, type PlaybackStatus } from '../../composables/playerPlaybackStatus'

const props = defineProps<{
  track: PlayerTrack | null
  collapsed: boolean
}>()
const emit = defineEmits<{ (e: 'open'): void }>()

const player = usePlayer()
const positionSec = player.positionSec ?? ref(0)
const durationSec = player.durationSec ?? ref(0)
const toggle = () => player.toggle?.()
const next = () => player.next?.()
const previous = () => player.previous?.()

const playbackStatus = computed<PlaybackStatus>(() => player.playbackStatus?.value ?? 'idle')
const statusView = computed(() =>
  describePlaybackStatus(playbackStatus.value, player.playbackStatusDetail?.value ?? null),
)

const progressPct = computed(() => {
  const total = durationSec.value
  if (!props.track || !total || total <= 0) return 0
  return Math.min(100, Math.max(0, (positionSec.value / total) * 100))
})

// Anillo de avance: un degradado cónico del acento sobre la línea del tema.
const ringStyle = computed(() => ({
  background: props.track
    ? `conic-gradient(var(--accent) ${progressPct.value}%, var(--border) 0)`
    : 'var(--border)',
}))

function formatTime(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return '0:00'
  const m = Math.floor(sec / 60)
  const s = Math.floor(sec % 60)
  return `${m}:${s.toString().padStart(2, '0')}`
}
</script>
