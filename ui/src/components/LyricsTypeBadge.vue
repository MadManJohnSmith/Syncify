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
  unknown: 'help',
};

const TONES: Record<ActiveLyricsType, string> = {
  synced: 'bg-blue-500/10 text-blue-500',
  timed: 'bg-cyan-500/10 text-cyan-500',
  plain: 'bg-gray-500/10 text-gray-500',
  unknown: 'bg-gray-500/10 text-gray-400',
};

const type = computed<ActiveLyricsType>(() => deriveActiveLyricsType(props as LyricsTypeSignals));
const label = computed(() => lyricsTypeLabel(type.value));
const title = computed(() => `Lyrics type: ${label.value}${type.value === 'unknown' ? ' (no active version)' : ''}`);
const sizeClass = computed(() => (props.size === 'sm' ? 'px-2 py-1 text-xs' : 'px-2 py-0.5 text-[10px]'));
const iconSizeClass = computed(() => (props.size === 'sm' ? 'text-[14px]' : 'text-[12px]'));
</script>
