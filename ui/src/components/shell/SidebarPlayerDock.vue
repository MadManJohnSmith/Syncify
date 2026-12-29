<template>
  <!-- Dock del reproductor al pie de la barra lateral (Stitch «Estructura
       Base»): la tarjeta abre el reproductor completo y, con algo sonando y la
       barra expandida, lleva la barra de avance de la pista, el tiempo y
       anterior / reproducir / siguiente. El botón de letras abre encima una
       tarjeta con las letras sincronizadas que se queda hasta volver a
       pulsarlo o Esc (pruebas v0.6.6: antes se abría al pasar el cursor). -->
  <div
    class="shrink-0 mt-2 flex flex-col min-h-0"
    data-testid="sidebar-player-dock"
    @pointerenter="onEnter"
    @pointerleave="onLeave"
    @keydown.esc="closePeek"
  >
    <!-- #55: con el reproductor completo abierto la tarjeta no se monta: si no,
         había dos LyricsPane sincronizados a la vez, uno detrás del otro. -->
    <SidebarLyricsPeek
      v-if="track && !collapsed && !fullscreenOpen"
      :track="track"
      :open="peekOpen"
      :prefetch="pointerHere"
    />
    <div
      class="rounded-xl border border-line bg-surface"
      :class="[track && !collapsed ? 'p-2' : 'p-1', collapsed ? 'self-center' : '']"
      data-testid="sidebar-player-card"
      @contextmenu.prevent="openTrackMenu"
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
      <!-- X-52: con la barra plegada queda play/pause bajo la portada. -->
      <button
        v-if="track && collapsed"
        type="button"
        class="mx-auto mt-1 w-8 h-8 rounded-full flex items-center justify-center bg-accent-soft text-ink hover:bg-elevated transition-colors"
        :title="statusView.label"
        :aria-label="statusView.label"
        :data-status="playbackStatus"
        data-testid="sidebar-player-toggle-collapsed"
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
      <div
        v-if="track && !collapsed"
        class="flex items-center justify-between gap-2 px-1 pt-2"
        data-testid="sidebar-player-controls"
      >
        <span class="text-[10px] font-medium text-ink-2 tabular-nums" data-testid="sidebar-player-time">
          {{ formatTime(positionSec) }} / {{ formatTime(durationSec) }}
        </span>
        <div class="flex items-center gap-0.5">
          <FavoriteButton :id="track.id" :name="track.title" :initial="track.isFavorite" size="sm" />
          <AudioOutputDeviceSwitcher variant="sidebar" test-id-prefix="sidebar-output-device" />
          <button
            type="button"
            class="w-8 h-8 rounded-md flex items-center justify-center transition-colors"
            :class="peekOpen ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:bg-elevated hover:text-ink'"
            :title="peekOpen ? 'Hide lyrics' : 'Show lyrics'"
            :aria-label="peekOpen ? 'Hide lyrics' : 'Show lyrics'"
            :aria-pressed="peekOpen"
            data-testid="sidebar-player-lyrics"
            @click="togglePeek"
          >
            <span class="material-symbols-outlined text-[16px]">lyrics</span>
          </button>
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
      <div
        v-if="!collapsed && hasPlaybackError"
        class="mt-2 rounded-lg border border-error/30 bg-error/10 px-2 py-2 flex flex-col gap-2"
        role="alert"
        data-testid="sidebar-player-error"
      >
        <div class="flex items-start gap-2 min-w-0">
          <span
            class="material-symbols-outlined text-[16px] text-error shrink-0"
            aria-hidden="true"
          >{{ statusView.icon }}</span>
          <p
            class="text-xs text-ink leading-snug break-words min-w-0"
            data-testid="sidebar-player-error-detail"
          >{{ playbackStatusDetail || statusView.label }}</p>
        </div>
        <div class="flex items-center gap-2">
          <button
            type="button"
            class="btn btn--secondary btn--compact text-xs flex-1"
            data-testid="sidebar-player-retry"
            @click="retryCurrent"
          >Retry</button>
          <button
            type="button"
            class="btn btn--ghost btn--compact text-xs flex-1"
            data-testid="sidebar-player-skip"
            @click="next"
          >Skip</button>
        </div>
      </div>
    </div>
    <!-- #49: el menú contextual central también en el mini reproductor -->
    <ContextMenu
      :open="!!trackMenuAt"
      :x="trackMenuAt?.x ?? 0"
      :y="trackMenuAt?.y ?? 0"
      :items="miniTrackMenu"
      testid-prefix="mini-context"
      @close="trackMenuAt = null"
    />
  </div>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import NowPlayingNavButton from '../player/NowPlayingNavButton.vue'
import SeekBar from '../ui/SeekBar.vue'
import SidebarLyricsPeek from './SidebarLyricsPeek.vue'
import ContextMenu from '../ui/ContextMenu.vue'
import FavoriteButton from '../FavoriteButton.vue'
import AudioOutputDeviceSwitcher from '../player/AudioOutputDeviceSwitcher.vue'
import { trackMenu, type MenuItem } from '../../actions/contextMenu'
import { useEntityActions } from '../../composables/useEntityActions'
import { usePlayer, type PlayerTrack } from '../../composables/usePlayer'
import { formatClock as formatTime } from '../../utils/clock'
import { describePlaybackStatus, type PlaybackStatus } from '../../composables/playerPlaybackStatus'

const props = defineProps<{
  track: PlayerTrack | null
  collapsed: boolean
}>()
const emit = defineEmits<{ (e: 'open'): void }>()

const player = usePlayer()
const entityActions = useEntityActions()
const trackMenuAt = ref<{ x: number; y: number } | null>(null)
function openTrackMenu(event: MouseEvent) {
  if (props.track) trackMenuAt.value = { x: event.clientX, y: event.clientY }
}
const miniTrackMenu = computed<MenuItem[]>(() => {
  const track = props.track
  if (!track || !trackMenuAt.value) return []
  // Lo que ya suena no se vuelve a poner: «Play Now» abre el reproductor completo.
  return trackMenu(track, {
    ...entityActions.trackHandlers(track),
    playNow: undefined,
    playNext: undefined,
    addToPlayQueue: undefined,
    leading: [{ id: 'open-player', label: 'Open full player', icon: 'open_in_full', run: () => emit('open') }],
  })
})
const fullscreenOpen = computed(() => player.isFullscreenOpen?.value === true)
const positionSec = player.positionSec ?? ref(0)
const durationSec = player.durationSec ?? ref(0)
const toggle = () => player.toggle?.()
const retryCurrent = () => (player.retryCurrent ? player.retryCurrent() : player.toggle?.())
const next = () => player.next?.()
const previous = () => player.previous?.()
const seek = (sec: number) => player.seek?.(sec)

const playbackStatus = computed<PlaybackStatus>(() => player.playbackStatus?.value ?? 'idle')
const playbackStatusDetail = computed<string | null>(() => player.playbackStatusDetail?.value ?? null)
const hasPlaybackError = computed(() =>
  playbackStatus.value === 'error' || playbackStatus.value === 'unavailable',
)
const statusView = computed(() =>
  describePlaybackStatus(playbackStatus.value, playbackStatusDetail.value),
)

// Letras: las abre y las cierra el botón (o Esc); se quedan abiertas aunque
// el cursor salga. Pasar el cursor por el reproductor solo pide ya la letra,
// para que esté lista al pulsar.
const peekOpen = ref(false)
const pointerHere = ref(false)

function onEnter(event: PointerEvent) {
  if (event.pointerType === 'touch') return
  pointerHere.value = true
}

function onLeave() {
  pointerHere.value = false
}

function togglePeek() {
  peekOpen.value = !peekOpen.value
}

function closePeek() {
  peekOpen.value = false
}

watch(() => props.collapsed || !props.track, (hidden) => {
  if (hidden) closePeek()
})
</script>
