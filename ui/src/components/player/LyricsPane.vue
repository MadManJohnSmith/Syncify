<template>
  <div
    class="lyrics-pane relative flex-1 min-h-0"
    :class="{ 'lyrics-pane--compact': compact }"
    data-testid="lyrics-pane"
    :data-reduced-motion="reducedMotion ? 'true' : 'false'"
  >
    <ScrollRegion
      :ref="setScrollerRef"
      label="Lyrics"
      class="lyrics-scroll h-full overflow-y-auto"
      data-testid="lyrics-scroll"
      @wheel.passive="onUserGesture"
      @touchmove.passive="onUserGesture"
      @pointerdown="onPointerDown"
      @keydown="onScrollKey"
    >
      <!-- Synchronized: lines (line/word/syllable) and instrumental breaks -->
      <template v-if="isSynced">
        <template v-for="(item, i) in items" :key="item.kind === 'line' ? `l${item.index}` : `b${item.startSec}`">
          <div
            v-if="item.kind === 'break'"
            :ref="el => setItemRef(el, i)"
            class="lyrics-break"
            role="img"
            aria-label="Instrumental break"
            data-testid="lyrics-break"
            :data-state="itemState(i, activeIndex, firstActiveIndex)"
            :style="{ '--lyric-opacity': lyricOpacity(distanceToActive(i)) }"
          >
            <span
              v-for="dot in 3"
              :key="dot"
              class="lyrics-break__dot"
              :class="{ 'is-lit': i === activeIndex && breakProgress > (dot - 1) / 3 }"
            ></span>
          </div>

          <button
            v-else-if="item.line.words.length === 0"
            type="button"
            :ref="el => setItemRef(el, i)"
            class="lyrics-line"
            :data-testid="`lyric-line-${item.index}`"
            :data-state="itemState(i, activeIndex, firstActiveIndex)"
            :data-voice="item.line.voice"
            :aria-current="isActive(i) ? 'true' : undefined"
            :dir="textDirection(item.line.text || (item.line.backing?.text ?? ''))"
            :style="{ '--lyric-opacity': lyricOpacity(distanceToActive(i)) }"
            @click="emit('seek', item.line.timeSec)"
            @keydown.enter.prevent="emit('seek', item.line.timeSec)"
            @keydown.space.prevent="emit('seek', item.line.timeSec)"
          >
            <!-- Per-word/syllable fill (LY10, #181); no inline timings → line-level highlight -->
            <span v-if="singerLabels[i]" class="sr-only">{{ singerLabels[i] }}: </span>
            <span v-if="item.line.text" class="lyrics-line__text block">{{ item.line.text }}</span>
            <LyricsBacking
              v-if="item.line.backing"
              :backing="item.line.backing"
              :position-sec="displayPos"
              :sounding="soundingItems.has(i)"
              :reduced-motion="reducedMotion"
            />
          </button>

          <div
            v-else
            :ref="el => setItemRef(el, i)"
            class="lyrics-line lyrics-line--words"
            :data-testid="`lyric-line-${item.index}`"
            :data-state="itemState(i, activeIndex, firstActiveIndex)"
            :data-voice="item.line.voice"
            :aria-current="isActive(i) ? 'true' : undefined"
            :dir="textDirection(item.line.text)"
            :style="{ '--lyric-opacity': lyricOpacity(distanceToActive(i)) }"
          >
            <span v-if="singerLabels[i]" class="sr-only">{{ singerLabels[i] }}: </span>
            <p class="lyrics-line__text">
              <button
                v-for="(word, wIdx) in item.line.words"
                :key="wIdx"
                type="button"
                :data-testid="`lyric-word-${item.index}-${wIdx}`"
                :data-word-start="word.startSec"
                :class="['karaoke-word', wordClass(i, item, wIdx)]"
                :style="wordStyle(i, item, wIdx)"
                @click.stop="emit('seek', word.startSec)"
                >{{ word.text }}</button>
            </p>
            <LyricsBacking
              v-if="item.line.backing"
              :backing="item.line.backing"
              :position-sec="displayPos"
              :sounding="soundingItems.has(i)"
              :reduced-motion="reducedMotion"
              interactive
              @click="emit('seek', item.line.backing.startSec)"
            />
          </div>
        </template>
      </template>

      <!-- Plain text: stanzas, readable measure, no dump look -->
      <article v-else class="lyrics-plain select-text" data-testid="lyrics-plain">
        <p v-for="(stanza, sIdx) in stanzas" :key="sIdx" class="lyrics-plain__stanza" data-testid="lyrics-plain-stanza">
          <span v-for="(text, lIdx) in stanza" :key="lIdx" class="lyrics-plain__line" :dir="textDirection(text)">{{ text }}</span>
        </p>
      </article>
      <LyricsCredit v-if="lyricsDocument.credit" :credit="lyricsDocument.credit" />
    </ScrollRegion>

    <Transition name="lyrics-resume">
      <button
        v-if="isSynced && paused && activeIndex >= 0"
        type="button"
        class="lyrics-resume"
        data-testid="lyrics-resume-scroll"
        :aria-label="compact ? 'Back to current line' : undefined"
        :title="compact ? 'Back to current line' : undefined"
        @click="resume"
      >
        <span class="material-symbols-outlined text-base" aria-hidden="true">my_location</span>
        <span v-if="!compact">Back to current line</span>
      </button>
    </Transition>
  </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type Ref } from 'vue'
import ScrollRegion from '../ui/ScrollRegion.vue'
import LyricsBacking from './LyricsBacking.vue'
import LyricsCredit from './LyricsCredit.vue'
import { useLyricsAutoScroll } from '../../composables/useLyricsAutoScroll'
import { useReducedMotion } from '../../composables/useReducedMotion'
import { findActiveWordIndex } from '../../utils/lrcParser'
import {
  backingSpans,
  buildLyricsItems,
  findActiveItemIndex,
  firstActiveItemIndex,
  nextStartSec,
  textDirection,
  findInstrumentalBreak,
  interpolatePosition,
  itemDistance,
  itemState,
  lyricOpacity,
  soundingBacking,
  splitPlainStanzas,
  voiceLabels,
  wordFill,
  wordState,
  type LyricsDocument,
  type LyricsLineItem,
  type PositionAnchor,
} from '../../utils/lyricsPresentation'

const props = defineProps<{
  lyricsDocument: LyricsDocument
  /** Último tick real de posición del motor (llega pocas veces por segundo). */
  positionSec?: number
  /** Non-evaluated reactive source wrapper to avoid re-rendering parent templates on ticks. */
  positionSource?: { positionSec: Ref<number> }
  /** Si suena: solo entonces se interpola el relleno entre ticks (#823). */
  playing?: boolean
  playbackRate?: number
  /** Versión reducida para la barra lateral: mismo karaoke, tipografía pequeña. */
  compact?: boolean
}>()
const emit = defineEmits<{ (e: 'seek', sec: number): void }>()

const reducedMotion = useReducedMotion()
const scroller = ref<HTMLElement | null>(null)
const itemElements: Record<number, HTMLElement> = {}

function setScrollerRef(inst: unknown) {
  scroller.value = inst instanceof HTMLElement
    ? inst
    : (inst as { el?: HTMLElement | null } | null)?.el ?? null
}

// #823: `displayPos` es la posición con la que se pinta. Sigue al tick real y,
// mientras suena, el bucle de frames la adelanta solo cuando cambia la línea o
// la palabra activa; el avance dentro de una palabra escribe `--word-fill`
// directamente en el DOM, sin re-renderizar la línea por frame.
const resolvedPositionSec = computed(() => props.positionSource?.positionSec.value ?? props.positionSec ?? 0)
const displayPos = ref(resolvedPositionSec.value)
let anchor: PositionAnchor = { positionSec: resolvedPositionSec.value, atMs: nowMs() }

const isSynced = computed(() => props.lyricsDocument.lines.length > 0)
const items = computed(() => buildLyricsItems(props.lyricsDocument.lines))
const activeIndex = computed(() => findActiveItemIndex(items.value, displayPos.value))
const firstActiveIndex = computed(() => firstActiveItemIndex(items.value, activeIndex.value))
const isActive = (index: number) => index >= firstActiveIndex.value && index <= activeIndex.value
const distanceToActive = (index: number) =>
  isActive(index) ? 0 : itemDistance(index, index < firstActiveIndex.value ? firstActiveIndex.value : activeIndex.value)
const breakProgress = computed(() => findInstrumentalBreak(items.value, displayPos.value)?.progress ?? 0)
const singerLabels = computed(() => voiceLabels(items.value))
const backings = computed(() => backingSpans(items.value))
const soundingItems = computed(() => new Set(soundingBacking(backings.value, displayPos.value).map(span => span.itemIndex)))
const stanzas = computed(() => splitPlainStanzas(props.lyricsDocument.plainText))

function setItemRef(el: unknown, index: number) {
  if (el && (el as HTMLElement).nodeType === 1) itemElements[index] = el as HTMLElement
  else delete itemElements[index]
}

const { paused, follow, resume, notifyUserScroll } = useLyricsAutoScroll({
  container: scroller,
  reducedMotion,
  target: () => (activeIndex.value >= 0 ? itemElements[firstActiveIndex.value] ?? null : null),
})

function onUserGesture() {
  if (isSynced.value) notifyUserScroll()
}

/** Only a press on the scroller itself (its scrollbar) is a scroll gesture; pressing a line is a seek. */
function onPointerDown(event: PointerEvent) {
  if (event.target === scroller.value) onUserGesture()
}

const SCROLL_KEYS = new Set(['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End'])
function onScrollKey(event: KeyboardEvent) {
  if (SCROLL_KEYS.has(event.key)) onUserGesture()
}

watch(activeIndex, () => follow())

// A different lyric (new track or a refreshed version) starts from the top.
// PL-42: the same words read again (resume, queue edit) keep the reader's place.
watch(() => JSON.stringify(props.lyricsDocument), () => {
  if (scroller.value) scroller.value.scrollTop = 0
  nextTick(follow)
})

onMounted(() => nextTick(follow))

function nowMs(): number {
  return typeof performance !== 'undefined' ? performance.now() : Date.now()
}

// Cada tick real re-ancla la interpolación: cubre seek (también hacia atrás),
// pausa y reanudación sin estado extra.
watch(resolvedPositionSec, (pos) => {
  anchor = { positionSec: pos, atMs: nowMs() }
  displayPos.value = pos
})

function wordIndexAt(itemIndex: number, positionSec: number): number {
  const item = items.value[itemIndex]
  return item?.kind === 'line' ? findActiveWordIndex(item.line.words, positionSec) : -1
}

/** Coros que suenan y su palabra: si cambia, hay que volver a pintar. */
function backingKey(positionSec: number): string {
  return soundingBacking(backings.value, positionSec)
    .map(span => `${span.itemIndex}:${findActiveWordIndex(span.backing.words, positionSec)}`)
    .join()
}

function paintBacking(positionSec: number) {
  for (const { itemIndex, backing, endSec } of soundingBacking(backings.value, positionSec)) {
    const word = findActiveWordIndex(backing.words, positionSec)
    const el = itemElements[itemIndex]?.querySelector<HTMLElement>('.backing-word--active')
    if (word >= 0 && el) el.style.setProperty('--word-fill', `${wordFill(backing.words, word, positionSec, endSec, false, 2)}%`)
  }
}

let frameHandle: number | null = null

function stopFrames() {
  if (frameHandle !== null && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(frameHandle)
  frameHandle = null
}

function frame() {
  frameHandle = null
  if (!props.playing || reducedMotion.value || !isSynced.value) return
  const pos = interpolatePosition(anchor, nowMs(), true, props.playbackRate ?? 1)
  const line = findActiveItemIndex(items.value, pos)
  const group: number[] = []
  for (let i = firstActiveItemIndex(items.value, line); i >= 0 && i <= line; i++) group.push(i)
  if (line !== activeIndex.value || group.some(i => wordIndexAt(i, pos) !== wordIndexAt(i, displayPos.value))
    || backingKey(pos) !== backingKey(displayPos.value)) {
    // Cambió la línea o la palabra: un único re-render pinta los nuevos estados.
    displayPos.value = pos
  } else {
    for (const i of group) {
      const item = items.value[i]
      const word = wordIndexAt(i, pos)
      const el = itemElements[i]?.querySelector<HTMLElement>('.karaoke-word--active')
      if (word >= 0 && item?.kind === 'line' && el) {
        const nextStart = nextStartSec(items.value, i)
        el.style.setProperty('--word-fill', `${wordFill(item.line.words, word, pos, nextStart, false, 2)}%`)
      }
    }
    paintBacking(pos)
  }
  frameHandle = requestAnimationFrame(frame)
}

function startFrames() {
  if (frameHandle !== null || typeof requestAnimationFrame !== 'function') return
  frameHandle = requestAnimationFrame(frame)
}

watch(
  () => props.playing && !reducedMotion.value && isSynced.value,
  (animate) => {
    if (animate) {
      // Reanudar sin tick nuevo: el reloj parte de ahora, no del tick viejo.
      anchor = { positionSec: resolvedPositionSec.value, atMs: nowMs() }
      displayPos.value = resolvedPositionSec.value
      startFrames()
    } else stopFrames()
  },
  { immediate: true },
)
onBeforeUnmount(stopFrames)

/** Class of a word inside the active line: sung, being sung (wipe), or pending. */
function wordClass(itemIndex: number, item: LyricsLineItem, wordIdx: number): string {
  if (!isActive(itemIndex)) return ''
  return `karaoke-word--${wordState(item.line.words, wordIdx, displayPos.value)}`
}

function wordStyle(itemIndex: number, item: LyricsLineItem, wordIdx: number): Record<string, string> | undefined {
  if (!isActive(itemIndex)) return undefined
  if (wordState(item.line.words, wordIdx, displayPos.value) !== 'active') return undefined
  const nextStart = nextStartSec(items.value, itemIndex)
  const percent = wordFill(item.line.words, wordIdx, displayPos.value, nextStart, reducedMotion.value, 2)
  return { '--word-fill': `${percent}%` }
}
</script>

<style scoped>
.lyrics-scroll {
  /* Room above/below so the first and last lines can reach the centre. */
  padding: 38vh 1rem;
  overscroll-behavior: contain;
  scrollbar-width: thin;
  -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 14%, #000 86%, transparent 100%);
  mask-image: linear-gradient(to bottom, transparent 0, #000 14%, #000 86%, transparent 100%);
}

.lyrics-line {
  --lyric-opacity: 1;
  margin: 0.15rem 0;
  padding: 0.35em 0.6em;
  border-radius: 0.7em;
  cursor: pointer;
  user-select: text;
  text-align: start;
  font-family: var(--font-display);
  font-weight: 700;
  font-size: clamp(1.5rem, 1.05rem + 1.7vw, 2.6rem);
  line-height: 1.22;
  letter-spacing: -0.01em;
  color: var(--text-1);
  opacity: var(--lyric-opacity);
  transform: scale(0.95);
  transform-origin: left center;
  /* #56: avance más ligero. Escala más corta (0.95 → 1) y una curva que
     arranca rápido y frena suave, para que el cambio de línea fluya en vez
     de saltar. */
  transition:
    opacity 0.6s cubic-bezier(0.22, 1, 0.36, 1),
    transform 0.6s cubic-bezier(0.22, 1, 0.36, 1),
    color 0.6s cubic-bezier(0.22, 1, 0.36, 1),
    filter 0.6s cubic-bezier(0.22, 1, 0.36, 1);
  will-change: transform, opacity;
}

/* PL-65: la línea de derecha a izquierda escala desde su borde de inicio. */
.lyrics-line[dir='rtl'] {
  transform-origin: right center;
}

/* #56: tres estados distintos. Lo ya cantado se ve en un tono apagado y algo
   desenfocado; la línea actual, nítida y a tamaño completo; lo que viene,
   con el color normal del texto y atenuado por distancia. */
.lyrics-line[data-state='past'] {
  color: var(--text-2);
  filter: blur(0.4px);
}

.lyrics-line[data-state='upcoming'] {
  color: var(--text-1);
}

.lyrics-line[data-state='active'] {
  transform: scale(1);
}

.lyrics-line[data-state='active']:not(.lyrics-line--words) {
  color: var(--accent);
}

.lyrics-line:hover {
  opacity: max(var(--lyric-opacity), 0.72);
}

.lyrics-line:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

button.lyrics-line {
  appearance: none;
  background: transparent;
  border: 0;
  text-align: inherit;
  width: 100%;
}

.lyrics-line__text {
  margin: 0;
  overflow-wrap: anywhere;
}

/* LY10 (#181): karaoke wipe. Sung words keep the accent; the active word is
   filled left-to-right with the sung share (`--word-fill`), and pending words
   stay dim so the eye sees what is coming. */
.karaoke-word {
  appearance: none;
  background-color: transparent;
  border: 0;
  padding: 0;
  font: inherit;
  color: inherit;
  text-align: inherit;
  display: inline;
  white-space: pre-wrap;
  cursor: pointer;
  /* #850: sin transición de color. Al pasar de «activa» (color transparente
     sobre el degradado) a «cantada» (color de acento) un fundido de color
     deja el texto semitransparente sin degradado: parpadeo al gris. El cambio
     de estado debe ser instantáneo; el barrido ya lo da `--word-fill`. */
  transition: none;
}

.karaoke-word:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 3px;
}

.karaoke-word--sung {
  color: var(--accent);
}

/* #56: lo que falta por cantar en la línea actual ya no usa el gris más
   tenue (se perdía con poco contraste): es el color del texto a media
   opacidad, así el borde entre cantado y pendiente se lee de un vistazo. */
.karaoke-word--pending {
  color: color-mix(in srgb, var(--text-1) 45%, transparent);
}

/* El barrido lleva un borde suave de 6 puntos en lugar de un corte duro, y
   la palabra activa tiene un halo leve del acento: marca dónde va la canción
   sin destellos. */
.karaoke-word--active {
  background-image: linear-gradient(
    90deg,
    var(--accent) 0 max(0%, calc(var(--word-fill, 0%) - 3%)),
    color-mix(in srgb, var(--text-1) 45%, transparent) min(100%, calc(var(--word-fill, 0%) + 3%)) 100%
  );
  -webkit-background-clip: text;
  background-clip: text;
  color: transparent;
  filter: drop-shadow(0 0 0.28em color-mix(in srgb, var(--accent) 35%, transparent));
}

/* PL-65: el barrido sigue el sentido de lectura. */
.lyrics-line[dir='rtl'] .karaoke-word--active {
  background-image: linear-gradient(
    270deg,
    var(--accent) 0 max(0%, calc(var(--word-fill, 0%) - 3%)),
    color-mix(in srgb, var(--text-1) 45%, transparent) min(100%, calc(var(--word-fill, 0%) + 3%)) 100%
  );
}

/* ADR-0031: quién canta se ve por el lado. Las líneas sin `data-voice` (el
   primer cantante y toda letra sin voces) no cambian. */
.lyrics-line[data-voice='other'] {
  padding-inline-start: 18%;
  text-align: end;
  transform-origin: right center;
}
.lyrics-line[data-voice='other'][dir='rtl'] {
  transform-origin: left center;
}
.lyrics-line[data-voice='group'] {
  text-align: center;
  transform-origin: center;
}

/* Instrumental break: three dots that light up with the break's progress. */
.lyrics-break {
  --lyric-opacity: 1;
  display: flex;
  align-items: center;
  gap: 0.6rem;
  height: 3rem;
  padding: 0 0.6em;
  opacity: var(--lyric-opacity);
  transition: opacity 0.5s ease;
}

.lyrics-break__dot {
  width: 0.7rem;
  height: 0.7rem;
  border-radius: 999px;
  background: var(--text-3);
  transition: background-color 0.4s ease, transform 0.4s ease;
}

.lyrics-break__dot.is-lit {
  background: var(--accent);
}

.lyrics-break[data-state='active'] .lyrics-break__dot {
  animation: lyrics-breathe 1.8s ease-in-out infinite;
}
.lyrics-break[data-state='active'] .lyrics-break__dot:nth-child(2) { animation-delay: 0.25s; }
.lyrics-break[data-state='active'] .lyrics-break__dot:nth-child(3) { animation-delay: 0.5s; }

@keyframes lyrics-breathe {
  0%, 100% { transform: scale(0.8); }
  50% { transform: scale(1.2); }
}

/* Plain text: comfortable measure, stanza rhythm. */
.lyrics-plain {
  max-width: 36rem;
  margin: 0 auto;
  font-size: 1.25rem;
  line-height: 1.9;
  color: var(--text-1);
}

.lyrics-plain__stanza {
  margin: 0 0 2rem;
}

.lyrics-plain__line {
  display: block;
}

.lyrics-resume {
  position: absolute;
  left: 50%;
  bottom: 1rem;
  transform: translateX(-50%);
  display: inline-flex;
  align-items: center;
  gap: 0.4rem;
  padding: 0.45rem 0.9rem;
  border-radius: 999px;
  border: 1px solid var(--border-strong);
  background: var(--surface-2);
  color: var(--text-1);
  font-size: 0.8rem;
  font-weight: 600;
  box-shadow: var(--shadow-pop);
  cursor: pointer;
}

.lyrics-resume:hover {
  border-color: var(--accent);
  color: var(--accent);
}

.lyrics-resume-enter-active,
.lyrics-resume-leave-active {
  transition: opacity 0.25s ease, transform 0.25s ease;
}

.lyrics-resume-enter-from,
.lyrics-resume-leave-to {
  opacity: 0;
  transform: translate(-50%, 0.5rem);
}

/* Compact: the sidebar peek. Same karaoke and states, sidebar-sized type,
   room above/below scaled to its short height. */
.lyrics-pane--compact {
  container-type: size;
}
.lyrics-pane--compact .lyrics-scroll {
  padding: 42cqh 0.25rem;
  scrollbar-width: none;
  -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 22%, #000 78%, transparent 100%);
  mask-image: linear-gradient(to bottom, transparent 0, #000 22%, #000 78%, transparent 100%);
}
.lyrics-pane--compact .lyrics-scroll::-webkit-scrollbar { display: none; }
.lyrics-pane--compact .lyrics-line {
  margin: 0.1rem 0;
  padding: 0.2em 0.35em;
  border-radius: 0.5em;
  font-size: 0.95rem;
  line-height: 1.3;
}
.lyrics-pane--compact .lyrics-break {
  height: 1.6rem;
  gap: 0.35rem;
  padding: 0 0.35em;
}
.lyrics-pane--compact .lyrics-break__dot {
  width: 0.4rem;
  height: 0.4rem;
}
.lyrics-pane--compact .lyrics-plain {
  font-size: 0.8rem;
  line-height: 1.6;
}
.lyrics-pane--compact .lyrics-plain__stanza { margin: 0 0 0.9rem; }
.lyrics-pane--compact .lyrics-resume {
  bottom: 0.4rem;
  padding: 0.3rem;
}

/* prefers-reduced-motion: no transitions, no animations, no smooth scroll. */
@media (prefers-reduced-motion: reduce) {
  .lyrics-line,
  .karaoke-word,
  .lyrics-break,
  .lyrics-break__dot,
  .lyrics-resume-enter-active,
  .lyrics-resume-leave-active {
    transition: none !important;
    animation: none !important;
  }
  .lyrics-line { transform: none; }
}

.lyrics-pane[data-reduced-motion='true'] .lyrics-line,
.lyrics-pane[data-reduced-motion='true'] .karaoke-word,
.lyrics-pane[data-reduced-motion='true'] .lyrics-break,
.lyrics-pane[data-reduced-motion='true'] .lyrics-break__dot {
  transition: none !important;
  animation: none !important;
}
.lyrics-pane[data-reduced-motion='true'] .lyrics-line { transform: none; }
.lyrics-pane[data-reduced-motion='true'] .karaoke-word--active { filter: none; }
</style>
