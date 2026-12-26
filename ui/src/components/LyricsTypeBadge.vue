<template>
  <span
    :class="[
      'inline-flex items-center gap-1 font-medium rounded',
      sizeClass,
      TONES[type],
    ]"
    :title="title"
    :data-lyrics-type="type"
  >
    <span class="material-symbols-outlined" :class="iconSizeClass">{{ ICONS[type] }}</span>
    <span v-if="!iconOnly">{{ label }}</span>
  </span>
</template>

<script setup lang="ts">
import { computed } from 'vue';
import {
  deriveActiveLyricsType,
  lyricsTypeLabel,
  syncLevelLabel,
  type ActiveLyricsType,
  type LyricsTypeSignals,
} from '@/utils/lyricsType';

const props = withDefaults(defineProps<{
  syncLevel?: string | null;
  lyricsType?: string | null;
  hasContent?: boolean | null;
  iconOnly?: boolean;
  size?: 'xs' | 'sm';
}>(), {
  syncLevel: null,
  lyricsType: null,
  hasContent: null,
  iconOnly: false,
  size: 'xs',
});

const ICONS: Record<ActiveLyricsType, string> = {
  synced: 'lyrics',
  timed: 'timer',
  plain: 'notes',
  instrumental: 'music_note',
  unknown: 'help',
};

const TONES: Record<ActiveLyricsType, string> = {
  synced: 'bg-info/10 text-info',
  timed: 'bg-accent-soft text-accent',
  plain: 'bg-elevated text-ink-2',
  instrumental: 'bg-elevated text-ink-2',
  unknown: 'bg-elevated text-ink-3',
};

const type = computed<ActiveLyricsType>(() => deriveActiveLyricsType(props as LyricsTypeSignals));
const label = computed(() => (
  type.value === 'synced' && props.syncLevel?.trim().toLowerCase() === 'syllable'
    ? syncLevelLabel('syllable')
    : lyricsTypeLabel(type.value)
));
const title = computed(() => `Lyrics type: ${label.value}${type.value === 'unknown' ? ' (no active version)' : ''}`);
const sizeClass = computed(() => (props.size === 'sm' ? 'px-2 py-1 text-xs' : 'px-2 py-0.5 text-[10px]'));
const iconSizeClass = computed(() => (props.size === 'sm' ? 'text-[14px]' : 'text-[12px]'));
</script>
