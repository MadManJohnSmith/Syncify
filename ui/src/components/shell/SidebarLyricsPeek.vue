<template>
  <!-- Letras al pasar el cursor por el reproductor de la barra lateral. Crece
       hacia arriba dentro del flujo de la barra (el menú se encoge y se
       desplaza), así que nunca tapa contenido ni sale de la barra. Sin fondo:
       solo el karaoke, con un desvanecido arriba y abajo. -->
  <Transition name="lyrics-peek">
    <div
      v-if="visible"
      class="lyrics-peek"
      data-testid="sidebar-lyrics-peek"
      role="region"
      aria-label="Lyrics"
    >
      <div class="lyrics-peek__clip">
        <div class="lyrics-peek__body">
          <LyricsPane
            v-if="hasLyrics"
            compact
            :lyrics-document="lyricsDocument"
            :position-sec="positionSec"
            :playing="playing"
            :playback-rate="playbackRate"
            @seek="onSeek"
          />
          <p
            v-else-if="searching"
            class="m-auto text-xs text-ink-3 text-center"
            role="status"
            data-testid="peek-lyrics-searching"
          >Searching for lyrics…</p>
          <div
            v-else-if="error"
            class="m-auto flex flex-col items-center gap-2 px-2 text-center"
            role="alert"
            data-testid="peek-lyrics-error"
          >
            <p class="text-xs text-error leading-snug break-words" data-testid="peek-lyrics-error-detail">
              Couldn't load lyrics: {{ error }}
            </p>
            <button
              type="button"
              class="btn btn--secondary btn--compact text-xs"
              data-testid="peek-lyrics-retry"
              @click="retryLyrics"
            >Retry</button>
          </div>
          <p
            v-else
            class="m-auto text-xs text-ink-3 text-center"
            role="status"
            data-testid="peek-lyrics-empty"
          >No lyrics for this track</p>
        </div>
      </div>
    </div>
  </Transition>
</template>

<script setup lang="ts">
import { computed, ref, toRef } from 'vue'
import LyricsPane from '../player/LyricsPane.vue'
import { ensureLyrics } from '../../composables/useNowPlayingExtras'
import { usePlayer, type PlayerTrack } from '../../composables/usePlayer'
import { useTrackLyrics } from '../../composables/useTrackLyrics'

const props = defineProps<{
  track: PlayerTrack | null
  /** El usuario está sobre el reproductor (o le dio foco). */
  open: boolean
  /** El cursor acaba de entrar: pedir ya la letra para que esté al abrir. */
  prefetch?: boolean
}>()

const player = usePlayer()
const positionSec = computed(() => player.positionSec?.value ?? 0)
const playing = computed(() => player.isPlaying?.value ?? false)
const playbackRate = computed(() => player.playbackRate?.value ?? 1)

const { lyricsDocument, searching, error } = useTrackLyrics(toRef(props, 'track'), computed(() => props.open || props.prefetch === true))

function retryLyrics() {
  if (props.track) void ensureLyrics(props.track, true)
}

const hasLyrics = computed(() => lyricsDocument.value.quality !== 'none')
// PL-34: la tarjeta abierta siempre dice algo, también sin letra o buscándola.
const visible = computed(() => props.open)

const lastSeek = ref<number | null>(null)
function onSeek(sec: number) {
  lastSeek.value = sec
  player.seek?.(sec)
}

defineExpose({ hasLyrics, lastSeek })
</script>

<style scoped>
/* La altura se anima con la fila de la rejilla (0fr → 1fr): la barra recoloca
   el menú en cada fotograma en lugar de saltar. */
.lyrics-peek {
  display: grid;
  grid-template-rows: 1fr;
  min-height: 0;
  transition:
    grid-template-rows var(--motion-peek) var(--motion-ease),
    opacity var(--motion-peek) var(--motion-ease);
}

.lyrics-peek__clip {
  min-height: 0;
  overflow: hidden;
}

.lyrics-peek__body {
  display: flex;
  height: clamp(6rem, 30vh, 14rem);
  padding-bottom: 0.25rem;
  transition: transform var(--motion-peek) var(--motion-ease);
}

.lyrics-peek-enter-from,
.lyrics-peek-leave-to {
  grid-template-rows: 0fr;
  opacity: 0;
}

.lyrics-peek-enter-from .lyrics-peek__body,
.lyrics-peek-leave-to .lyrics-peek__body {
  transform: translateY(1.5rem);
}
</style>
