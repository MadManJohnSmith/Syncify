<template>
  <!-- ADR-0031: coros de una línea, más pequeños y a su propio tiempo. -->
  <component
    :is="interactive ? 'button' : 'span'"
    :type="interactive ? 'button' : undefined"
    class="lyrics-backing"
    :class="{ 'is-sounding': sounding }"
    data-testid="lyrics-backing"
    :data-sounding="sounding ? 'true' : 'false'"
  >
    <span class="sr-only">Backing vocals: </span>
    <template v-if="backing.words.length > 0">
      <span
        v-for="(word, index) in backing.words"
        :key="index"
        :class="['backing-word', wordClass(index)]"
        :style="wordStyle(index)"
      >{{ word.text }}</span>
    </template>
    <template v-else>{{ backing.text }}</template>
  </component>
</template>

<script setup lang="ts">
import type { BackingLine } from '../../utils/lrcParser'
import { wordFill, wordState } from '../../utils/lyricsPresentation'

const props = defineProps<{
  backing: BackingLine
  positionSec: number
  sounding: boolean
  reducedMotion: boolean
  /** Con las palabras de la línea en botones propios, los coros también lo son. */
  interactive?: boolean
}>()

function wordClass(index: number): string {
  return props.sounding ? `backing-word--${wordState(props.backing.words, index, props.positionSec)}` : ''
}

function wordStyle(index: number): Record<string, string> | undefined {
  if (wordClass(index) !== 'backing-word--active') return undefined
  const { words, endSec } = props.backing
  return { '--word-fill': `${wordFill(words, index, props.positionSec, endSec ?? null, props.reducedMotion, 2)}%` }
}
</script>

<style scoped>
.lyrics-backing {
  appearance: none;
  display: block;
  width: 100%;
  margin: 0.15em 0 0;
  padding: 0;
  border: 0;
  background: transparent;
  font: inherit;
  font-size: 0.62em;
  font-weight: 600;
  line-height: 1.3;
  text-align: inherit;
  overflow-wrap: anywhere;
  color: color-mix(in srgb, var(--text-1) 60%, transparent);
  cursor: pointer;
}

.lyrics-backing.is-sounding {
  color: var(--text-1);
}

.lyrics-backing:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 3px;
}

.backing-word {
  white-space: pre-wrap;
}

.backing-word--sung {
  color: var(--accent);
}

.backing-word--pending {
  color: color-mix(in srgb, var(--text-1) 45%, transparent);
}

/* El mismo barrido que la línea principal, sin halo. */
.backing-word--active {
  --sweep: 90deg;
  background-image: linear-gradient(
    var(--sweep),
    var(--accent) 0 max(0%, calc(var(--word-fill, 0%) - 3%)),
    color-mix(in srgb, var(--text-1) 45%, transparent) min(100%, calc(var(--word-fill, 0%) + 3%)) 100%
  );
  -webkit-background-clip: text;
  background-clip: text;
  color: transparent;
}

[dir='rtl'] .backing-word--active {
  --sweep: 270deg;
}
</style>
