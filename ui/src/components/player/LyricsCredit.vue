<template>
  <!-- ADR-0031: atribución que pide la Fuente, siempre junto a la letra. -->
  <p class="lyrics-credit" data-testid="lyrics-credit">
    Lyrics from
    <a :href="credit.url" @click.prevent="open(credit.url)">{{ credit.source }}</a>
    <template v-if="credit.by">
      · submitted by
      <a v-if="credit.byUrl" :href="credit.byUrl" @click.prevent="open(credit.byUrl)">{{ credit.by }}</a>
      <template v-else>{{ credit.by }}</template>
    </template>
  </p>
</template>

<script setup lang="ts">
import { useToast } from '../../composables/useToast'
import { openExternal } from '../../utils/openExternal'
import type { LyricsCredit } from '../../utils/ttmlParser'

defineProps<{ credit: LyricsCredit }>()

const toast = useToast()

function open(url: string) {
  void openExternal(url).catch(error => toast.error('Could not open the link', String(error)))
}
</script>

<style scoped>
.lyrics-credit {
  margin: 1.5rem 0 0;
  padding: 0 0.6rem;
  font-size: 0.8rem;
  line-height: 1.5;
  color: var(--text-2);
}

.lyrics-credit a {
  color: inherit;
  text-decoration: underline;
  text-underline-offset: 2px;
}

.lyrics-credit a:hover {
  color: var(--accent);
}

.lyrics-credit a:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 3px;
}
</style>
