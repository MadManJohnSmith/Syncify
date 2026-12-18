<template>
  <!-- Dock del reproductor al pie de la barra lateral (Stitch «Estructura
       Base»): la tarjeta abre el reproductor completo y, con algo sonando y la
       barra expandida, lleva la barra de avance de la pista, el tiempo y
       anterior / reproducir / siguiente. Al pasar el cursor (o con el foco
       dentro) emergen encima las letras sincronizadas. -->
  <div
    class="shrink-0 mt-2 flex flex-col min-h-0"
    data-testid="sidebar-player-dock"
    @pointerenter="onEnter"
    @pointerleave="onLeave"
    @focusin="onFocusIn"
    @focusout="onFocusOut"
    @keydown.esc="closePeek"
  >
    <SidebarLyricsPeek
      v-if="track && !collapsed"
      :track-id="track.id"
      :open="peekOpen"
      :prefetch="pointerHere"
    />
    <div
      class="rounded-xl border border-line bg-surface"
      :class="[track && !collapsed ? 'p-2' : 'p-1', collapsed ? 'self-center' : '']"
      data-testid="sidebar-player-card"
    >
      <NowPlayingNavButton :track="track" :collapsed="collapsed" @open="emit('open')" />
      <SeekBar
        v-if="track"
        variant="thin"
        :value="positionSec"
        :max="durationSec"
        :class="collapsed ? 'mt-1 mb-0.5' : 'mt-2'"
        data-testid="sidebar-player-seek"
        @seek="seek"
      />
      <div
        v-if="track && !collapsed"
        class="flex items-center justify-between gap-2 px-1 pt-2"
        data-testid="sidebar-player-controls"
      >
        <span class="text-[10px] font-medium text-ink-2 tabular-nums" data-testid="sidebar-player-time">
          {{ formatTime(positionSec) }} / {{ formatTime(durationSec) }}
        </span>
        <div class="flex items-center gap-0.5">
          <button
            type="button"
            class="w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
            title="Previous track"
            aria-label="Previous track"
            data-testid="sidebar-player-prev"
            @click="previous"
          >
            <span class="material-symbols-outlined text-[16px]">skip_previous</span>
          </button>
          <button
            type="button"
            class="w-8 h-8 rounded-full flex items-center justify-center bg-accent-soft text-ink hover:bg-elevated transition-colors"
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
            class="w-8 h-8 rounded-md flex items-center justify-center text-ink-2 hover:bg-elevated hover:text-ink transition-colors"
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
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import NowPlayingNavButton from '../player/NowPlayingNavButton.vue'
import SeekBar from '../ui/SeekBar.vue'
import SidebarLyricsPeek from './SidebarLyricsPeek.vue'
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
const seek = (sec: number) => player.seek?.(sec)

const playbackStatus = computed<PlaybackStatus>(() => player.playbackStatus?.value ?? 'idle')
const statusView = computed(() =>
  describePlaybackStatus(playbackStatus.value, player.playbackStatusDetail?.value ?? null),
)

// Intención de mirar las letras: abrir tras una pausa corta (pasar el cursor
// de camino a otro sitio no las despliega) y cerrar con algo de margen (salir
// un instante del borde no las pliega).
const OPEN_DELAY_MS = 140
const CLOSE_DELAY_MS = 260
const peekOpen = ref(false)
const pointerHere = ref(false)
let pointerInside = false
let focusInside = false
let timer: ReturnType<typeof setTimeout> | null = null

function clearTimer() {
  if (timer !== null) clearTimeout(timer)
  timer = null
}

function schedule(open: boolean, delay: number) {
  clearTimer()
  if (peekOpen.value === open) return
  timer = setTimeout(() => {
    timer = null
    peekOpen.value = open
  }, delay)
}

function onEnter(event: PointerEvent) {
  if (event.pointerType === 'touch') return
  pointerInside = true
  pointerHere.value = true
  schedule(true, OPEN_DELAY_MS)
}

function onLeave() {
  pointerInside = false
  pointerHere.value = false
  if (!focusInside) schedule(false, CLOSE_DELAY_MS)
}

function onFocusIn() {
  focusInside = true
  clearTimer()
  peekOpen.value = true
}

function onFocusOut(event: FocusEvent) {
  const nextTarget = event.relatedTarget as Node | null
  if (nextTarget && (event.currentTarget as HTMLElement).contains(nextTarget)) return
  focusInside = false
  if (!pointerInside) schedule(false, CLOSE_DELAY_MS)
}

function closePeek() {
  clearTimer()
  peekOpen.value = false
}

watch(() => props.collapsed || !props.track, (hidden) => {
  if (hidden) closePeek()
})
onBeforeUnmount(clearTimer)

function formatTime(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return '0:00'
  const m = Math.floor(sec / 60)
  const s = Math.floor(sec % 60)
  return `${m}:${s.toString().padStart(2, '0')}`
}
</script>
